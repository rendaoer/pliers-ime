//! 托盘图标：让 Noctalia / waybar / KDE 这类带 tray 的桌面**自动**看见 pliers 的中/英状态。
//!
//! 注册一个 `org.kde.StatusNotifierItem`（SNI），桌面的 StatusNotifierWatcher 会枚举到它。
//! 图标是 `pliers-popup` 画的单色「中」/「英」/「?」，22/33/44px 各一份
//!（1.5x 屏正好用 33px，不会被缩放糊掉），并准备浅色/深色两套配色，随系统主题自动切换。
//!
//! 状态更新采用**事件驱动推送**（主循环在模式/配置/系统主题变更时通过 channel 瞬时推送），
//! 空闲时零定时唤醒、零 socket 轮询；左键直接切中英文，右键为极简平铺菜单（无子菜单、无滚动条），
//! 完整与连续配置点击「打开配置面板…」直接唤起独立全屏 TUI。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use ksni::blocking::TrayMethods;
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Icon, ToolTip, Tray};
use pliers_engine::skin::{self, SystemColorScheme};

use crate::control;

const UNKNOWN: u8 = 0;
const CHINESE: u8 = 1;
const ENGLISH: u8 = 2;

mod icon;
mod labels;
mod launch;
mod menu;

#[cfg(test)]
mod tests;

use icon::{Icons, render_icons};
use labels::{scheme_label, theme_summary};
use menu::{mode_toggle_item, panel_and_footer_items, quick_switches};

/// 最新帧覆盖信箱：高频推送时直接覆盖旧帧，永不阻塞主循环且永不丢失最终状态
struct Mailbox {
    latest: Option<String>,
    closed: bool,
}

/// 主循环持有的事件驱动托盘推送句柄（非阻塞发送，绝不卡主循环）
pub(crate) struct TrayHandle {
    mailbox: Arc<(Mutex<Mailbox>, Condvar)>,
}

impl TrayHandle {
    /// 将最新 `OK\t...` 状态推送给托盘后台线程；若托盘线程尚未消费上一帧，直接用最新状态覆盖
    pub(crate) fn push_status(&self, status_reply: &str) {
        if let Ok(mut box_) = self.mailbox.0.lock() {
            box_.latest = Some(status_reply.to_string());
            self.mailbox.1.notify_one();
        }
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        if let Ok(mut box_) = self.mailbox.0.lock() {
            box_.closed = true;
            self.mailbox.1.notify_one();
        }
    }
}

/// 托盘菜单与提示要用的那一小份现状（从 `status` 里挑出来）。
#[derive(Clone, PartialEq, Eq)]
struct Snapshot {
    mode: u8,
    kind: String,
    layout: String,
    scheme_label: String,
    punctuation: bool,
    learn: bool,
    traditional: bool,
    /// 配置中的主题名（`auto` / `light` / `dark` / 内置名 / 自定义皮肤）
    popup_theme: String,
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
            punctuation: true,
            learn: true,
            traditional: false,
            popup_theme: skin::THEME_AUTO.into(),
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
                "chinese_punctuation" => snapshot.punctuation = value == "true",
                "learn" => snapshot.learn = value == "true",
                "traditional" => snapshot.traditional = value == "true",
                "popup_theme" => snapshot.popup_theme = value.to_string(),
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
    socket: PathBuf,
}

impl PliersTray {
    fn toggle_mode(&mut self) {
        // `quiet`：托盘自己就是状态反馈，不用再在光标处弹「中/英」。
        // 图标立刻翻过去，控制命令丢到后台线程发 —— 主循环处理完后也会再次推回精确状态。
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
            "{} · {} · 主题：{} · 左键切中英，右键快捷菜单",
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
            // 顶部状态摘要
            StandardItem {
                label: format!("pliers · {} · {}", mode_word(s.mode), scheme_label(s)),
                enabled: false,
                ..Default::default()
            }
            .into(),
            // 快捷中英文切换
            mode_toggle_item(s),
            MenuItem::Separator,
        ];
        items.extend(quick_switches(s));
        items.push(MenuItem::Separator);
        items.extend(panel_and_footer_items());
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

/// 起托盘（事件驱动，无定时轮询）。`initial_status` 为主循环当前 `OK\t...` 状态快照。
///
/// 起不来不是致命错误：没有 SNI host（比如纯 sway 没装 tray）就安静地不显示，
/// 输入法照常打字。
pub(crate) fn spawn(socket: &Path, initial_status: &str, debug: bool) -> Option<TrayHandle> {
    let socket = socket.to_path_buf();
    let icons = Arc::new(render_icons());
    let initial = Snapshot::parse(initial_status);
    let tray = PliersTray {
        snapshot: initial.clone(),
        icons,
        socket,
    };

    let handle = match tray.assume_sni_available(true).spawn() {
        Ok(handle) => handle,
        Err(e) => {
            if debug {
                eprintln!("pliers: 托盘图标没起来（{e}）");
            }
            return None;
        }
    };

    let mailbox = Arc::new((
        Mutex::new(Mailbox {
            latest: None,
            closed: false,
        }),
        Condvar::new(),
    ));
    let worker_mailbox = Arc::clone(&mailbox);
    let spawned = std::thread::Builder::new()
        .name("pliers-tray".into())
        .spawn(move || {
            let mut last = initial;
            // 完全阻塞等待主循环事件推送：空闲时 0 唤醒、0 CPU、0 socket 请求；
            // 高频切换自动合并为最新一帧，绝不丢失最终状态
            loop {
                let latest = {
                    let Ok(mut guard) = worker_mailbox.0.lock() else {
                        return;
                    };
                    while guard.latest.is_none() && !guard.closed {
                        let Ok(next_guard) = worker_mailbox.1.wait(guard) else {
                            return;
                        };
                        guard = next_guard;
                    }
                    match guard.latest.take() {
                        Some(reply) => reply,
                        None => return,
                    }
                };
                let state = Snapshot::parse(&latest);
                if state == last {
                    continue;
                }
                last = state.clone();
                // update 返回 None = 托盘服务已经关了，线程收工
                if handle.update(|tray| tray.snapshot = state).is_none() {
                    return;
                }
                if debug {
                    eprintln!(
                        "pliers: 托盘状态推送 → {}（主题：{} / 系统：{}）",
                        mode_word(last.mode),
                        last.effective_theme,
                        last.system_theme.as_str()
                    );
                }
            }
        });
    if let Err(e) = spawned {
        if debug {
            eprintln!("pliers: 托盘线程起不来：{e}");
        }
        return None;
    }
    Some(TrayHandle { mailbox })
}

fn mode_of(value: &str) -> u8 {
    match value {
        "中" => CHINESE,
        "英" => ENGLISH,
        _ => UNKNOWN,
    }
}

fn mode_word(value: u8) -> &'static str {
    match value {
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
