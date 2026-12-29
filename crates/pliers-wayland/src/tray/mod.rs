//! 托盘图标：让 Noctalia / waybar / KDE 这类带 tray 的桌面**自动**看见 pliers 的中/英状态。
//!
//! 这就是 Steam 那种"一启动就出现在状态栏"的同一条路：注册一个
//! `org.kde.StatusNotifierItem`（SNI），桌面的 StatusNotifierWatcher 会枚举到它。
//! Wayland 的 input-method 协议本身没有状态字段，所以输入法要自己把状态**说出去**；
//! SNI 是现成的、所有 tray 都认的标准。
//!
//! 图标是 `pliers-popup` 画的单色「中」/「英」/「?」，22/33/44px 各一份
//!（1.5x 屏正好用 33px，不会被缩放糊掉），并准备浅色/深色两套配色，随系统主题自动切换。
//! 托盘每 500ms 通过控制 socket 读一次 `status`，菜单里的输入方案/双拼键位/主题/布局/开关
//! 都跟着它走；左键直接切中英文，右键是配置菜单。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Icon, ToolTip, Tray};
use pliers_engine::skin::{self, SystemColorScheme};

use crate::{control, theme};

const UNKNOWN: u8 = 0;
const CHINESE: u8 = 1;
const ENGLISH: u8 = 2;

mod icon;
mod labels;
mod menu;

#[cfg(test)]
mod tests;

use icon::{Icons, render_icons};
use labels::{discover_tray_fonts, scheme_label, theme_summary};
use menu::{footer_items, grouped_items, mode_toggle_item, switch_items};

/// 托盘菜单要用的那一小份现状（从 `status` 里挑出来）。
///
/// 不直接存整个 `status`：它带词库大小、路径这些大字符串，菜单用不上；
/// 而且托盘每 500ms 轮询一次，字段越少越轻。
#[derive(Clone, PartialEq, Eq)]
struct Snapshot {
    mode: u8,
    kind: String,
    layout: String,
    scheme_label: String,
    sentence: bool,
    punctuation: bool,
    english: bool,
    predict: bool,
    learn: bool,
    traditional: bool,
    auto_space: bool,
    indicator: bool,
    candidates: usize,
    toggle: String,
    page_keys: String,
    wubi_ready: bool,
    /// 配置中的主题名（`auto` / `light` / `dark` / 内置名 / 自定义皮肤）
    popup_theme: String,
    /// 候选框排列方向：`horizontal` / `vertical`
    popup_layout: String,
    /// 配置的候选框字体（空表示自动选择）
    popup_font: String,
    /// 当前实际生效的候选框字体家族名
    popup_font_actual: String,
    /// 系统配色偏好（浅色 / 深色）
    system_theme: SystemColorScheme,
    /// 当前实际生效的主题名
    effective_theme: String,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            mode: UNKNOWN,
            kind: String::new(),
            layout: String::new(),
            scheme_label: String::new(),
            sentence: false,
            punctuation: false,
            english: false,
            predict: false,
            learn: true,
            traditional: false,
            auto_space: false,
            indicator: false,
            candidates: 7,
            toggle: String::new(),
            page_keys: "arrows,page".into(),
            wubi_ready: false,
            popup_theme: skin::THEME_AUTO.into(),
            popup_layout: "horizontal".into(),
            popup_font: String::new(),
            popup_font_actual: String::new(),
            system_theme: SystemColorScheme::Light,
            effective_theme: "light".into(),
        }
    }
}

impl Snapshot {
    /// 从控制 socket 的 `OK\t名=值\t…` 那一行里挑字段
    fn parse(reply: &str) -> Self {
        let mut snapshot = Self::default();
        for field in reply.trim_start_matches("OK").split('\t') {
            let Some((key, value)) = field.split_once('=') else {
                continue;
            };
            match key {
                "mode" => snapshot.mode = mode_of(value),
                "kind" => snapshot.kind = value.to_string(),
                "layout" => snapshot.layout = value.to_string(),
                "scheme_label" => snapshot.scheme_label = value.to_string(),
                "sentence" => snapshot.sentence = value == "true",
                "chinese_punctuation" => snapshot.punctuation = value == "true",
                "english" => snapshot.english = value == "true",
                "predict" => snapshot.predict = value == "true",
                "learn" => snapshot.learn = value == "true",
                "traditional" => snapshot.traditional = value == "true",
                "auto_space" => snapshot.auto_space = value == "true",
                "indicator" => snapshot.indicator = value == "true",
                "candidates" => snapshot.candidates = value.parse().unwrap_or(7),
                "toggle" => snapshot.toggle = value.to_string(),
                "page_keys" => snapshot.page_keys = value.to_string(),
                "wubi_ready" => snapshot.wubi_ready = value == "true",
                "popup_theme" => snapshot.popup_theme = value.to_string(),
                "popup_layout" => snapshot.popup_layout = value.to_string(),
                "popup_font" => snapshot.popup_font = value.to_string(),
                "popup_font_actual" => snapshot.popup_font_actual = value.to_string(),
                "system_theme" => snapshot.system_theme = parse_system_theme(value),
                "effective_theme" => snapshot.effective_theme = value.to_string(),
                _ => {}
            }
        }
        snapshot
    }
}

/// SNI 的 `Tray` 实现：图标/提示/菜单都从 `snapshot` 现算
struct PliersTray {
    snapshot: Snapshot,
    icons: Arc<Icons>,
    /// 系统已安装的可用中文字体家族（启动时扫描一次，供托盘快捷切换）
    font_choices: Arc<Vec<String>>,
    socket: PathBuf,
}

impl PliersTray {
    fn toggle_mode(&mut self) {
        // `quiet`：托盘自己就是状态反馈，不用再在光标处弹「中/英」。
        // 图标立刻翻过去，控制命令丢到后台线程发 —— 点击不等 socket 往返，
        // 也不卡桌面的 DBus 线程；下一次 500ms 轮询会校正。
        let next = match self.snapshot.mode {
            CHINESE => ENGLISH,
            ENGLISH => CHINESE,
            _ => UNKNOWN,
        };
        if next != UNKNOWN {
            self.snapshot.mode = next;
        }
        fire(self.socket.clone(), "toggle quiet");
    }
}

impl Tray for PliersTray {
    fn id(&self) -> String {
        "pliers".into()
    }

    fn title(&self) -> String {
        "pliers".into()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons
            .for_state(self.snapshot.mode, self.snapshot.system_theme)
            .to_vec()
    }

    fn tool_tip(&self) -> ToolTip {
        let description = format!(
            "{} · {} · 主题：{} · 左键切中英，右键配置",
            mode_word(self.snapshot.mode),
            scheme_label(&self.snapshot),
            theme_summary(&self.snapshot),
        );
        ToolTip {
            title: "pliers 输入法".into(),
            description,
            icon_pixmap: self
                .icons
                .for_state(self.snapshot.mode, self.snapshot.system_theme)
                .to_vec(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32, _xdg_token: Option<String>) {
        self.toggle_mode();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let s = &self.snapshot;
        let mut items: Vec<MenuItem<Self>> = vec![
            // 第一行：当前状态摘要
            StandardItem {
                label: format!("pliers · {} · {}", mode_word(s.mode), scheme_label(s)),
                enabled: false,
                ..Default::default()
            }
            .into(),
            // 第二行：一键切换中英文（对不触发左键 activate 的面板尤其方便）
            mode_toggle_item(s),
            MenuItem::Separator,
        ];
        items.extend(grouped_items(s, &self.font_choices));
        items.push(MenuItem::Separator);
        items.extend(switch_items(s));
        items.push(MenuItem::Separator);
        items.extend(footer_items());
        items
    }
}

/// 后台发一条控制命令：菜单/点击回调不能阻塞桌面的 DBus 线程
fn fire(socket: PathBuf, command: impl Into<String>) {
    let command = command.into();
    std::thread::spawn(move || {
        let _ = control::send(&socket, &command);
    });
}

/// 菜单里改一项：乐观更新 snapshot，真正的 `save`（写回 config.toml）交给后台
fn save(tray: &mut PliersTray, command: String) {
    fire(tray.socket.clone(), format!("save {command}"));
}

/// 起托盘。`socket` 是输入法自己的控制 socket（`Control::path()`）。
///
/// 起不来不是致命错误：没有 SNI host（比如纯 sway 没装 tray）就安静地不显示，
/// 输入法照常打字。`debug` 时才把原因打到 stderr。
pub fn spawn(socket: &Path, debug: bool) {
    let socket = socket.to_path_buf();
    let icons = Arc::new(render_icons());
    let font_choices = Arc::new(discover_tray_fonts());
    let initial_system_theme = theme::detect();
    let tray = PliersTray {
        snapshot: Snapshot {
            system_theme: initial_system_theme,
            effective_theme: initial_system_theme.theme_name().into(),
            ..Snapshot::default()
        },
        icons,
        font_choices,
        socket: socket.clone(),
    };

    let handle = match tray.assume_sni_available(true).spawn() {
        Ok(handle) => handle,
        Err(e) => {
            if debug {
                eprintln!("pliers: 托盘图标没起来（{e}）");
            }
            return;
        }
    };

    let spawned = std::thread::Builder::new()
        .name("pliers-tray".into())
        .spawn(move || {
            // 主循环这时候才开始 serve_control：别只睡一个固定时间 ——
            // 合成器慢/机器忙的时候 200ms 可能还没轮到命令 socket。
            // 多试几次，真答上了再画，免得托盘先闪一下「?」
            let initial = (0..10)
                .find_map(|_| {
                    std::thread::sleep(Duration::from_millis(100));
                    read_state(&socket)
                })
                .unwrap_or_else(|| Snapshot {
                    system_theme: initial_system_theme,
                    effective_theme: initial_system_theme.theme_name().into(),
                    ..Snapshot::default()
                });
            let _ = handle.update(|tray| tray.snapshot = initial.clone());
            poll(handle, socket, initial, debug);
        });
    if let Err(e) = spawned
        && debug
    {
        eprintln!("pliers: 托盘线程起不来：{e}");
    }
}

/// 每 500ms 问一次 `status`，快照变了就通知 SNI host 重画图标/菜单
fn poll(handle: Handle<PliersTray>, socket: PathBuf, initial: Snapshot, debug: bool) {
    let mut last = initial;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        // 这一轮没问到（正在重载配置/切词库，主循环一时没空）：保持上一份状态，
        // 别把图标翻成「?」—— 500ms 后接着问就是了
        let Some(state) = read_state(&socket) else {
            continue;
        };
        if state == last {
            continue;
        }
        last = state.clone();
        // update 返回 None = 托盘服务已经关了（桌面重启等），线程可以收工
        if handle.update(|tray| tray.snapshot = state).is_none() {
            return;
        }
        if debug {
            eprintln!(
                "pliers: 托盘状态 → {}（主题：{} / 系统：{}）",
                mode_word(last.mode),
                last.effective_theme,
                last.system_theme.as_str()
            );
        }
    }
}

/// 问一次现状；没问着（socket 不在、实例正忙、回了个 ERR）就返回 `None`
fn read_state(socket: &Path) -> Option<Snapshot> {
    let reply = control::send(socket, "status").ok()?;
    if !reply.starts_with("OK") {
        return None;
    }
    Some(Snapshot::parse(&reply))
}

fn mode_of(value: &str) -> u8 {
    match value {
        "中" => CHINESE,
        "英" => ENGLISH,
        _ => UNKNOWN,
    }
}

fn mode_word(mode: u8) -> &'static str {
    match mode {
        CHINESE => "中文",
        ENGLISH => "英文",
        _ => "没在运行",
    }
}

fn parse_system_theme(value: &str) -> SystemColorScheme {
    if value.eq_ignore_ascii_case("dark") {
        SystemColorScheme::Dark
    } else {
        SystemColorScheme::Light
    }
}
