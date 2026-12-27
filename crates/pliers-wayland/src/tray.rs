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
use ksni::menu::{CheckmarkItem, MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{Icon, ToolTip, Tray};
use pliers_engine::skin::{self, SystemColorScheme};

use crate::{control, theme};

const UNKNOWN: u8 = 0;
const CHINESE: u8 = 1;
const ENGLISH: u8 = 2;

/// 浅色状态栏前景：深墨色字 + 柔和浅描边
const LIGHT_INK: [u8; 4] = [0x1F, 0x23, 0x28, 0xFF];
const LIGHT_OUTLINE: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x70];

/// 深色状态栏前景：柔白字 + 半透明深描边
const DARK_INK: [u8; 4] = [0xEC, 0xEC, 0xF0, 0xFF];
const DARK_OUTLINE: [u8; 4] = [0x00, 0x00, 0x00, 0x90];

/// 一组单色图标（1x / 1.5x / 2x）
struct GlyphSet {
    unknown: Vec<Icon>,
    chinese: Vec<Icon>,
    english: Vec<Icon>,
}

impl GlyphSet {
    fn for_mode(&self, mode: u8) -> &[Icon] {
        match mode {
            CHINESE => &self.chinese,
            ENGLISH => &self.english,
            _ => &self.unknown,
        }
    }
}

/// 浅色/深色两套托盘图标，随系统配色自动切换
struct Icons {
    light: GlyphSet,
    dark: GlyphSet,
}

impl Icons {
    fn for_state(&self, mode: u8, system_theme: SystemColorScheme) -> &[Icon] {
        match system_theme {
            SystemColorScheme::Light => self.light.for_mode(mode),
            SystemColorScheme::Dark => self.dark.for_mode(mode),
        }
    }
}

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
    /// 右键菜单样式：`grouped`（分组子菜单）/ `flat`（一层平铺）
    menu: String,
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
            menu: "grouped".into(),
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
                "tray_menu" => snapshot.menu = value.to_string(),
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

    fn activate(&mut self, _x: i32, _y: i32) {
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
        if s.menu == "flat" {
            items.extend(flat_items(s));
        } else {
            items.extend(grouped_items(s, &self.font_choices));
        }
        items.push(MenuItem::Separator);
        items.extend(switch_items(s));
        items.push(MenuItem::Separator);
        items.extend(footer_items(s));
        items
    }
}

/// 顶部快捷中英文切换项
fn mode_toggle_item(s: &Snapshot) -> MenuItem<PliersTray> {
    let (label, enabled) = match s.mode {
        CHINESE => ("切换为英文模式", true),
        ENGLISH => ("切换为中文模式", true),
        _ => ("切换中英文", false),
    };
    StandardItem {
        label: label.into(),
        enabled,
        activate: Box::new(|tray: &mut PliersTray| {
            tray.toggle_mode();
        }),
        ..Default::default()
    }
    .into()
}

/// 分组子菜单：紧凑整洁；保留「关闭二级菜单」以兼容 Noctalia 的向下展开弹层
fn grouped_items(s: &Snapshot, font_choices: &Arc<Vec<String>>) -> Vec<MenuItem<PliersTray>> {
    let mut items: Vec<MenuItem<PliersTray>> = vec![
        // Noctalia 里任何“叶子项”点下去都会关掉整个菜单；所以这个“关闭”项得
        // 做成一个带隐藏子项的 SubMenu：点击时宿主走 openSubmenuAtLevel(0, ...)，
        // 先把已经打开的子菜单收掉，再发现这层没有可显示的子项，就不会再开新的。
        // 它必须放在所有分组**上面**：子菜单是从分组行往下弹的，放在下面会被盖住。
        SubMenu {
            label: "关闭二级菜单".into(),
            submenu: vec![
                StandardItem {
                    label: String::new(),
                    visible: false,
                    ..Default::default()
                }
                .into(),
            ],
            ..Default::default()
        }
        .into(),
        SubMenu {
            label: format!("输入方案：{}", scheme_label(s)),
            submenu: vec![scheme_radio(s)],
            ..Default::default()
        }
        .into(),
    ];

    // 仅双拼时展示键位分组，避免全拼/五笔时灰占一行
    if s.kind == "double-pinyin" {
        items.push(
            SubMenu {
                label: format!("双拼键位：{}", layout_label(&s.layout)),
                submenu: vec![layout_radio(s)],
                ..Default::default()
            }
            .into(),
        );
    }

    items.push(
        SubMenu {
            label: format!("外观主题：{}", theme_summary(s)),
            submenu: vec![theme_radio(s, false)],
            ..Default::default()
        }
        .into(),
    );
    items.push(
        SubMenu {
            label: format!("候选布局：{}", popup_layout_label(&s.popup_layout)),
            submenu: vec![popup_layout_radio(s)],
            ..Default::default()
        }
        .into(),
    );
    if !font_choices.is_empty() {
        items.push(
            SubMenu {
                label: format!("候选字体：{}", font_summary(s)),
                submenu: vec![popup_font_radio(s, Arc::clone(font_choices))],
                ..Default::default()
            }
            .into(),
        );
    }
    items.push(
        SubMenu {
            label: format!("中英切换键：{}", toggle_label(&s.toggle)),
            submenu: vec![toggle_radio(s)],
            ..Default::default()
        }
        .into(),
    );
    items.push(
        SubMenu {
            label: format!("候选翻页键：{}", page_keys_label(&s.page_keys)),
            submenu: vec![page_keys_radio(s)],
            ..Default::default()
        }
        .into(),
    );
    items.push(
        SubMenu {
            label: format!("候选个数：{} 个", s.candidates),
            submenu: vec![candidates_radio(s)],
            ..Default::default()
        }
        .into(),
    );

    items
}

/// 一层平铺：每组一个灰色标题 + 直接的选项，点一下就能选，不会被盖住
fn flat_items(s: &Snapshot) -> Vec<MenuItem<PliersTray>> {
    let mut items: Vec<MenuItem<PliersTray>> = Vec::new();

    items.push(section(format!("输入方案：{}", scheme_label(s))));
    items.push(scheme_radio(s));

    if s.kind == "double-pinyin" {
        items.push(section(format!("双拼键位：{}", layout_label(&s.layout))));
        items.push(layout_radio(s));
    }

    // 平铺模式只铺开最常用的 3 项（跟随系统 / 浅色 / 深色），避免菜单过长
    items.push(section(format!("外观主题：{}", theme_summary(s))));
    items.push(theme_radio(s, true));

    items.push(section(format!(
        "候选布局：{}",
        popup_layout_label(&s.popup_layout)
    )));
    items.push(popup_layout_radio(s));

    items.push(section(format!("中英切换键：{}", toggle_label(&s.toggle))));
    items.push(toggle_radio(s));

    items.push(section(format!(
        "候选翻页键：{}",
        page_keys_label(&s.page_keys)
    )));
    items.push(page_keys_radio(s));

    items.push(section(format!("候选个数：{} 个", s.candidates)));
    items.push(candidates_radio(s));

    items
}

/// 输入方案单选组
fn scheme_radio(s: &Snapshot) -> MenuItem<PliersTray> {
    RadioGroup {
        selected: kind_index(&s.kind),
        select: Box::new(|tray: &mut PliersTray, index: usize| {
            let kind = ["full-pinyin", "double-pinyin", "wubi"][index.min(2)];
            tray.snapshot.kind = kind.into();
            if kind != "double-pinyin" {
                tray.snapshot.layout.clear();
            }
            if kind == "wubi" {
                tray.snapshot.sentence = false;
            }
            save(tray, format!("scheme.kind {kind}"));
        }),
        options: vec![
            RadioItem {
                label: "全拼".into(),
                ..Default::default()
            },
            RadioItem {
                label: "双拼".into(),
                ..Default::default()
            },
            RadioItem {
                label: if s.wubi_ready {
                    "五笔".into()
                } else {
                    "五笔（无 wubi.db）".into()
                },
                enabled: s.wubi_ready,
                ..Default::default()
            },
        ],
    }
    .into()
}

/// 双拼键位单选组
fn layout_radio(s: &Snapshot) -> MenuItem<PliersTray> {
    RadioGroup {
        selected: layout_index(&s.layout),
        select: Box::new(|tray: &mut PliersTray, index: usize| {
            let layout = ["natural", "flypy", "mspy"][index.min(2)];
            tray.snapshot.layout = layout.into();
            save(tray, format!("scheme.layout {layout}"));
        }),
        options: vec![
            RadioItem {
                label: "自然码".into(),
                ..Default::default()
            },
            RadioItem {
                label: "小鹤".into(),
                ..Default::default()
            },
            RadioItem {
                label: "微软".into(),
                ..Default::default()
            },
        ],
    }
    .into()
}

/// 完整主题列表（与 `POPUP_THEMES` 对齐，跟随系统与浅色置顶）
const FULL_THEME_KEYS: &[&str] = &[
    "auto",
    "light",
    "dark",
    "catppuccin-latte",
    "catppuccin-mocha",
    "nord",
    "tokyo-night",
    "gruvbox-dark",
];

/// 平铺模式精简主题列表（高频三项，避免平铺过长）
const COMPACT_THEME_KEYS: &[&str] = &["auto", "light", "dark"];

/// 外观主题单选组（`compact = true` 仅展示跟随系统 / 浅色 / 深色）
fn theme_radio(s: &Snapshot, compact: bool) -> MenuItem<PliersTray> {
    let keys = if compact {
        COMPACT_THEME_KEYS
    } else {
        FULL_THEME_KEYS
    };
    let options = keys
        .iter()
        .map(|&key| RadioItem {
            label: if key == "auto" {
                format!("跟随系统（当前：{}）", s.system_theme.label())
            } else {
                theme_name_label(key).to_string()
            },
            ..Default::default()
        })
        .collect();

    RadioGroup {
        selected: theme_index(&s.popup_theme, keys),
        select: Box::new(move |tray: &mut PliersTray, index: usize| {
            let chosen = keys[index.min(keys.len() - 1)];
            tray.snapshot.popup_theme = chosen.into();
            tray.snapshot.effective_theme = if chosen == "auto" {
                tray.snapshot.system_theme.theme_name().into()
            } else {
                chosen.into()
            };
            save(tray, format!("popup.theme {chosen}"));
        }),
        options,
    }
    .into()
}

/// 候选框排列方向单选组
fn popup_layout_radio(s: &Snapshot) -> MenuItem<PliersTray> {
    RadioGroup {
        selected: popup_layout_index(&s.popup_layout),
        select: Box::new(|tray: &mut PliersTray, index: usize| {
            let layout = ["horizontal", "vertical"][index.min(1)];
            tray.snapshot.popup_layout = layout.into();
            save(tray, format!("popup.layout {layout}"));
        }),
        options: vec![
            RadioItem {
                label: "横排".into(),
                ..Default::default()
            },
            RadioItem {
                label: "竖排".into(),
                ..Default::default()
            },
        ],
    }
    .into()
}

/// 候选框中文字体单选组（第 0 项为自动推荐，后面为系统已安装的优质中文字体）
fn popup_font_radio(s: &Snapshot, choices: Arc<Vec<String>>) -> MenuItem<PliersTray> {
    let mut options = vec![RadioItem {
        label: if s.popup_font_actual.is_empty() {
            "自动（推荐）".into()
        } else if s.popup_font.trim().is_empty() {
            format!("自动（当前：{}）", s.popup_font_actual)
        } else {
            "自动（恢复默认）".into()
        },
        ..Default::default()
    }];
    for fam in choices.iter() {
        options.push(RadioItem {
            label: fam.clone(),
            ..Default::default()
        });
    }
    let selected = if s.popup_font.trim().is_empty() {
        0
    } else {
        choices
            .iter()
            .position(|f| f.eq_ignore_ascii_case(s.popup_font.trim()))
            .map_or(0, |i| i + 1)
    };
    RadioGroup {
        selected,
        select: Box::new(move |tray: &mut PliersTray, index: usize| {
            if index == 0 {
                tray.snapshot.popup_font.clear();
                save(tray, "popup.font auto".to_string());
            } else if let Some(fam) = choices.get(index - 1) {
                tray.snapshot.popup_font = fam.clone();
                tray.snapshot.popup_font_actual = fam.clone();
                save(tray, format!("popup.font {fam}"));
            }
        }),
        options,
    }
    .into()
}

/// 中英切换键单选组
fn toggle_radio(s: &Snapshot) -> MenuItem<PliersTray> {
    RadioGroup {
        selected: toggle_index(&s.toggle),
        select: Box::new(|tray: &mut PliersTray, index: usize| {
            let keys = ["ctrl+space", "shift", "ctrl+space,shift"][index.min(2)];
            tray.snapshot.toggle = keys.into();
            save(tray, format!("engine.toggle_keys {keys}"));
        }),
        options: vec![
            RadioItem {
                label: "Ctrl+空格".into(),
                ..Default::default()
            },
            RadioItem {
                label: "轻按 Shift".into(),
                ..Default::default()
            },
            RadioItem {
                label: "两个都要".into(),
                ..Default::default()
            },
        ],
    }
    .into()
}

/// 候选翻页键单选组
fn page_keys_radio(s: &Snapshot) -> MenuItem<PliersTray> {
    const PRESETS: &[&str] = &[
        "arrows,page",
        "arrows,page,tab",
        "page,tab",
        "arrows,page,minus_equal",
    ];
    RadioGroup {
        selected: page_keys_index(&s.page_keys),
        select: Box::new(|tray: &mut PliersTray, index: usize| {
            let keys = PRESETS[index.min(PRESETS.len() - 1)];
            tray.snapshot.page_keys = keys.into();
            save(tray, format!("engine.page_keys {keys}"));
        }),
        options: vec![
            RadioItem {
                label: "↑/↓ + PgUp/PgDn（默认，Tab 选词）".into(),
                ..Default::default()
            },
            RadioItem {
                label: "↑/↓ + Tab + PgUp/PgDn".into(),
                ..Default::default()
            },
            RadioItem {
                label: "Tab + PgUp/PgDn（↑/↓ 选词）".into(),
                ..Default::default()
            },
            RadioItem {
                label: "↑/↓ + PgUp/PgDn + - / =".into(),
                ..Default::default()
            },
        ],
    }
    .into()
}

/// 候选个数单选组
fn candidates_radio(s: &Snapshot) -> MenuItem<PliersTray> {
    RadioGroup {
        selected: candidates_index(s.candidates),
        select: Box::new(|tray: &mut PliersTray, index: usize| {
            let count = [5, 7, 9][index.min(2)];
            tray.snapshot.candidates = count;
            save(tray, format!("dict.max_candidates {count}"));
        }),
        options: vec![
            RadioItem {
                label: "5 个".into(),
                ..Default::default()
            },
            RadioItem {
                label: "7 个".into(),
                ..Default::default()
            },
            RadioItem {
                label: "9 个".into(),
                ..Default::default()
            },
        ],
    }
    .into()
}

/// 常用功能开关区（分组与平铺共用）
fn switch_items(s: &Snapshot) -> Vec<MenuItem<PliersTray>> {
    vec![
        CheckmarkItem {
            label: "整句候选".into(),
            checked: s.sentence,
            enabled: s.kind != "wubi" && s.kind != "custom",
            activate: Box::new(|tray: &mut PliersTray| {
                let next = !tray.snapshot.sentence;
                tray.snapshot.sentence = next;
                save(tray, format!("scheme.sentence {next}"));
            }),
            ..Default::default()
        }
        .into(),
        CheckmarkItem {
            label: "中文标点".into(),
            checked: s.punctuation,
            activate: Box::new(|tray: &mut PliersTray| {
                let next = !tray.snapshot.punctuation;
                tray.snapshot.punctuation = next;
                save(tray, format!("engine.chinese_punctuation {next}"));
            }),
            ..Default::default()
        }
        .into(),
        CheckmarkItem {
            label: "英文候选".into(),
            checked: s.english,
            activate: Box::new(|tray: &mut PliersTray| {
                let next = !tray.snapshot.english;
                tray.snapshot.english = next;
                save(tray, format!("english.enabled {next}"));
            }),
            ..Default::default()
        }
        .into(),
        CheckmarkItem {
            label: "繁体输出".into(),
            checked: s.traditional,
            activate: Box::new(|tray: &mut PliersTray| {
                let next = !tray.snapshot.traditional;
                tray.snapshot.traditional = next;
                save(tray, format!("engine.traditional {next}"));
            }),
            ..Default::default()
        }
        .into(),
        CheckmarkItem {
            label: "中英自动空格".into(),
            checked: s.auto_space,
            activate: Box::new(|tray: &mut PliersTray| {
                let next = !tray.snapshot.auto_space;
                tray.snapshot.auto_space = next;
                save(tray, format!("engine.auto_space {next}"));
            }),
            ..Default::default()
        }
        .into(),
        CheckmarkItem {
            label: "联想候选".into(),
            checked: s.predict,
            activate: Box::new(|tray: &mut PliersTray| {
                let next = !tray.snapshot.predict;
                tray.snapshot.predict = next;
                save(tray, format!("engine.predict {next}"));
            }),
            ..Default::default()
        }
        .into(),
        CheckmarkItem {
            label: "隐私模式（暂停学习）".into(),
            checked: !s.learn,
            activate: Box::new(|tray: &mut PliersTray| {
                let next = !tray.snapshot.learn;
                tray.snapshot.learn = next;
                save(tray, format!("engine.learn {next}"));
            }),
            ..Default::default()
        }
        .into(),
        CheckmarkItem {
            label: "中英提示".into(),
            checked: s.indicator,
            activate: Box::new(|tray: &mut PliersTray| {
                let next = !tray.snapshot.indicator;
                tray.snapshot.indicator = next;
                save(tray, format!("engine.indicator {next}"));
            }),
            ..Default::default()
        }
        .into(),
    ]
}

/// 底部工具区：菜单样式切换 + 重新读配置（不抢占顶部常用操作视线）
fn footer_items(s: &Snapshot) -> Vec<MenuItem<PliersTray>> {
    vec![
        style_item(s),
        StandardItem {
            label: "重新读配置".into(),
            activate: Box::new(|tray: &mut PliersTray| {
                fire(tray.socket.clone(), "reload");
            }),
            ..Default::default()
        }
        .into(),
    ]
}

/// 菜单样式开关：分组（紧凑）/ 平铺（好翻）
fn style_item(s: &Snapshot) -> MenuItem<PliersTray> {
    let (label, next) = if s.menu == "flat" {
        ("切换为分组菜单", "grouped")
    } else {
        ("切换为平铺菜单", "flat")
    };
    StandardItem {
        label: label.into(),
        activate: Box::new(move |tray: &mut PliersTray| {
            tray.snapshot.menu = next.into();
            save(tray, format!("tray.menu {next}"));
        }),
        ..Default::default()
    }
    .into()
}

/// 菜单里的分组标题：灰掉、点不了，只给下面几项起个名（顺便显示当前值）
fn section(label: String) -> MenuItem<PliersTray> {
    StandardItem {
        label,
        enabled: false,
        ..Default::default()
    }
    .into()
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

fn scheme_label(s: &Snapshot) -> String {
    match s.kind.as_str() {
        "full-pinyin" => "全拼".into(),
        "double-pinyin" => format!("双拼·{}", layout_label(&s.layout)),
        "wubi" => "五笔".into(),
        "custom" => {
            if s.scheme_label.is_empty() {
                "自定义".into()
            } else {
                s.scheme_label.clone()
            }
        }
        "" => "未知".into(),
        other => other.into(),
    }
}

fn layout_label(layout: &str) -> &'static str {
    match layout {
        "natural" => "自然码",
        "flypy" => "小鹤",
        "mspy" => "微软",
        "" => "—",
        _ => "自定义",
    }
}

fn theme_name_label(theme: &str) -> &str {
    match theme.trim().to_ascii_lowercase().as_str() {
        "" | "auto" | "system" => "跟随系统",
        "light" => "浅色",
        "dark" => "深色",
        "catppuccin-latte" => "Catppuccin Latte",
        "catppuccin-mocha" => "Catppuccin Mocha",
        "nord" => "Nord",
        "tokyo-night" => "Tokyo Night",
        "gruvbox-dark" => "Gruvbox Dark",
        _ => theme,
    }
}

fn theme_summary(s: &Snapshot) -> String {
    let raw = s.popup_theme.trim();
    if raw.is_empty() || skin::is_auto_theme(raw) {
        format!("跟随系统（{}）", s.system_theme.label())
    } else {
        theme_name_label(raw).to_string()
    }
}

fn popup_layout_label(layout: &str) -> &'static str {
    match layout {
        "vertical" => "竖排",
        _ => "横排",
    }
}

fn font_summary(s: &Snapshot) -> String {
    let cfg = s.popup_font.trim();
    if cfg.is_empty() {
        if s.popup_font_actual.is_empty() {
            "自动".into()
        } else {
            format!("自动（{}）", s.popup_font_actual)
        }
    } else {
        cfg.to_string()
    }
}

/// 供托盘右键菜单展示的中文字体列表（过滤掉点阵兜底和日韩/繁体同源重复项，最多 8 个）
fn discover_tray_fonts() -> Vec<String> {
    let all = pliers_popup::list_chinese_fonts();
    let mut primary: Vec<String> = Vec::new();
    for info in &all {
        let low = info.family.to_ascii_lowercase();
        if low.contains("unifont") {
            continue;
        }
        // 托盘菜单保持精简：优先简体与通用中文字体，跳过同系列 TC/HK/JP/KR 变体
        if low.ends_with(" tc")
            || low.ends_with(" hk")
            || low.ends_with(" jp")
            || low.ends_with(" kr")
        {
            continue;
        }
        primary.push(info.family.clone());
        if primary.len() >= 8 {
            break;
        }
    }
    if primary.is_empty() {
        primary = all.into_iter().take(6).map(|f| f.family).collect();
    }
    primary
}

fn toggle_label(toggle: &str) -> &'static str {
    match toggle {
        "ctrl+space" => "Ctrl+空格",
        "shift" => "轻按 Shift",
        "ctrl+space,shift" => "两个都要",
        "" => "无",
        _ => "自定义",
    }
}

fn page_keys_label(keys: &str) -> &'static str {
    match keys {
        "arrows,page" | "page,arrows" => "↑/↓ + PgUp/Dn",
        "arrows,page,tab" | "arrows,tab,page" | "page,arrows,tab" => "↑/↓ + Tab + PgUp/Dn",
        "page,tab" | "tab,page" => "Tab + PgUp/Dn（↑/↓选词）",
        "arrows,page,minus_equal" | "arrows,page,tab,minus_equal" => "↑/↓ + PgUp/Dn + -=",
        "arrows,page,bracket" | "arrows,page,tab,bracket" => "↑/↓ + PgUp/Dn + []",
        "" => "无",
        _ => "自定义",
    }
}

// 下面几个 `index` 都是"当前值在选项里的下标"；认不出来的自定义值返回
// 选项个数（= 一个都不选中），别硬指到某个预设上、误导人
fn kind_index(kind: &str) -> usize {
    match kind {
        "full-pinyin" => 0,
        "double-pinyin" => 1,
        "wubi" => 2,
        _ => 3,
    }
}

fn layout_index(layout: &str) -> usize {
    match layout {
        "natural" => 0,
        "flypy" => 1,
        "mspy" => 2,
        _ => 3,
    }
}

fn theme_index(theme: &str, keys: &[&str]) -> usize {
    let trimmed = theme.trim();
    let normalized = if trimmed.is_empty() || skin::is_auto_theme(trimmed) {
        "auto".to_string()
    } else {
        trimmed.to_ascii_lowercase()
    };
    keys.iter()
        .position(|&k| k == normalized)
        .unwrap_or(keys.len())
}

fn popup_layout_index(layout: &str) -> usize {
    match layout {
        "horizontal" | "" => 0,
        "vertical" => 1,
        _ => 2,
    }
}

fn toggle_index(toggle: &str) -> usize {
    match toggle {
        "ctrl+space" => 0,
        "shift" => 1,
        "ctrl+space,shift" => 2,
        _ => 3,
    }
}

fn page_keys_index(keys: &str) -> usize {
    match keys {
        "arrows,page" | "page,arrows" => 0,
        "arrows,page,tab" | "arrows,tab,page" | "page,arrows,tab" => 1,
        "page,tab" | "tab,page" => 2,
        "arrows,page,minus_equal" | "arrows,page,tab,minus_equal" => 3,
        _ => 4,
    }
}

fn candidates_index(count: usize) -> usize {
    match count {
        5 => 0,
        7 => 1,
        9 => 2,
        _ => 3,
    }
}

fn render_icons() -> Icons {
    let painter = pliers_popup::Painter::new();
    Icons {
        light: GlyphSet {
            unknown: glyphs(&painter, "?", LIGHT_INK, LIGHT_OUTLINE),
            chinese: glyphs(&painter, "中", LIGHT_INK, LIGHT_OUTLINE),
            english: glyphs(&painter, "英", LIGHT_INK, LIGHT_OUTLINE),
        },
        dark: GlyphSet {
            unknown: glyphs(&painter, "?", DARK_INK, DARK_OUTLINE),
            chinese: glyphs(&painter, "中", DARK_INK, DARK_OUTLINE),
            english: glyphs(&painter, "英", DARK_INK, DARK_OUTLINE),
        },
    }
}

/// 同一套图标画 22px / 33px / 44px 三份，托盘按自己的尺寸挑。
/// 透明底、不填背景色 —— 仅文字与轻微描边，浅色/深色状态栏各用一套配色。
fn glyphs(
    painter: &pliers_popup::Painter,
    text: &str,
    ink: [u8; 4],
    outline: [u8; 4],
) -> Vec<Icon> {
    // 22 = 1x，33 = 1.5x，44 = 2x。给 1.5x 屏一张整数倍的图，避免被缩放糊掉
    [22, 33, 44]
        .into_iter()
        .map(|size| to_icon(&painter.render_glyph_styled(text, size, ink, outline)))
        .collect()
}

/// 候选框那套 BGRA **预乘** → SNI 要的 ARGB（网络字节序、非预乘）
fn to_icon(image: &pliers_popup::Image) -> Icon {
    let mut data = Vec::with_capacity(image.pixels.len());
    for pixel in image.pixels.as_chunks::<4>().0 {
        let (b, g, r, a) = (pixel[0], pixel[1], pixel[2], pixel[3]);
        let un = |channel: u8| -> u8 {
            if a == 0 {
                0
            } else {
                ((channel as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8
            }
        };
        data.extend_from_slice(&[a, un(r), un(g), un(b)]);
    }
    Icon {
        width: image.width,
        height: image.height,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_pixel(b: u8, g: u8, r: u8, a: u8) -> pliers_popup::Image {
        pliers_popup::Image {
            width: 1,
            height: 1,
            pixels: vec![b, g, r, a],
        }
    }

    #[test]
    fn 预乘_bgra_转成_argb() {
        // 预乘的半透明像素：R=48,G=32,B=16,A=128
        // 反预乘后 R=96,G=64,B=32，SNI 要的是 A,R,G,B
        let icon = to_icon(&one_pixel(16, 32, 48, 128));
        assert_eq!(icon.data, [128, 96, 64, 32]);

        // 不透明像素原样搬，只换字节序
        let icon = to_icon(&one_pixel(1, 2, 3, 255));
        assert_eq!(icon.data, [255, 3, 2, 1]);

        // 全透明像素就是全零
        let icon = to_icon(&one_pixel(9, 9, 9, 0));
        assert_eq!(icon.data, [0, 0, 0, 0]);
    }

    #[test]
    fn 解析_status_快照() {
        let reply = "OK\tkind=double-pinyin\tlayout=flypy\tsentence=true\
                     \tdict=…\tcandidates=7\tpool=90\ttoggle=ctrl+space,shift\
                     \tindicator=false\tchinese_punctuation=true\tenglish=false\
                     \tpredict=true\tpopup_theme=auto\tpopup_layout=vertical\
                     \tsystem_theme=dark\teffective_theme=dark\
                     \tenglish_limit=5\tmode=英";
        let snapshot = Snapshot::parse(reply);
        assert_eq!(snapshot.mode, ENGLISH);
        assert_eq!(snapshot.kind, "double-pinyin");
        assert_eq!(snapshot.layout, "flypy");
        assert!(snapshot.sentence);
        assert!(snapshot.punctuation);
        assert!(!snapshot.english);
        assert!(snapshot.predict);
        assert!(!snapshot.indicator);
        assert_eq!(snapshot.candidates, 7);
        assert_eq!(snapshot.toggle, "ctrl+space,shift");
        assert_eq!(snapshot.popup_theme, "auto");
        assert_eq!(snapshot.popup_layout, "vertical");
        assert_eq!(snapshot.system_theme, SystemColorScheme::Dark);
        assert_eq!(snapshot.effective_theme, "dark");
    }

    fn tray_with(kind: &str) -> PliersTray {
        PliersTray {
            snapshot: Snapshot {
                mode: CHINESE,
                kind: kind.into(),
                layout: if kind == "double-pinyin" {
                    "flypy".into()
                } else {
                    String::new()
                },
                scheme_label: String::new(),
                sentence: true,
                punctuation: true,
                english: true,
                predict: false,
                learn: true,
                traditional: false,
                auto_space: false,
                indicator: true,
                candidates: 7,
                toggle: "ctrl+space".into(),
                page_keys: "arrows,page".into(),
                wubi_ready: false,
                menu: "grouped".into(),
                popup_theme: "auto".into(),
                popup_layout: "horizontal".into(),
                popup_font: String::new(),
                popup_font_actual: "Noto Sans CJK SC".into(),
                system_theme: SystemColorScheme::Light,
                effective_theme: "light".into(),
            },
            icons: Arc::new(Icons {
                light: GlyphSet {
                    unknown: vec![Icon {
                        width: 1,
                        height: 1,
                        data: vec![255, 0, 0, 0],
                    }],
                    chinese: vec![Icon {
                        width: 1,
                        height: 1,
                        data: vec![255, 1, 1, 1],
                    }],
                    english: vec![Icon {
                        width: 1,
                        height: 1,
                        data: vec![255, 2, 2, 2],
                    }],
                },
                dark: GlyphSet {
                    unknown: vec![Icon {
                        width: 1,
                        height: 1,
                        data: vec![255, 250, 250, 250],
                    }],
                    chinese: vec![Icon {
                        width: 1,
                        height: 1,
                        data: vec![255, 240, 240, 240],
                    }],
                    english: vec![Icon {
                        width: 1,
                        height: 1,
                        data: vec![255, 230, 230, 230],
                    }],
                },
            }),
            font_choices: Arc::new(vec![
                "Noto Sans CJK SC".into(),
                "Noto Serif CJK SC".into(),
            ]),
            socket: PathBuf::new(),
        }
    }

    fn radio_groups(menu: &[MenuItem<PliersTray>]) -> Vec<&RadioGroup<PliersTray>> {
        menu.iter()
            .filter_map(|item| match item {
                MenuItem::RadioGroup(group) => Some(group),
                _ => None,
            })
            .collect()
    }

    fn flat_tray(kind: &str) -> PliersTray {
        let mut tray = tray_with(kind);
        tray.snapshot.menu = "flat".into();
        tray
    }

    #[test]
    fn 平铺菜单只有一层且含主题与布局() {
        // 平铺模式是为了绕开 Noctalia 的"二级菜单退不回一级"：选项全在同一层
        let menu = flat_tray("double-pinyin").menu();
        assert!(
            menu.iter()
                .all(|item| !matches!(item, MenuItem::SubMenu(_))),
            "平铺模式不该有 SubMenu"
        );

        let groups = radio_groups(&menu);
        assert_eq!(groups.len(), 7, "方案/键位/主题/布局/切换键/翻页键/候选数 共 7 组");
        assert_eq!(groups[0].selected, 1); // 双拼
        assert_eq!(groups[1].selected, 1); // 小鹤
        assert_eq!(groups[2].selected, 0); // 跟随系统
        assert_eq!(groups[2].options.len(), 3, "平铺主题精简为 3 项");
        assert_eq!(groups[3].selected, 0); // 横排
        assert_eq!(groups[4].selected, 0); // Ctrl+空格
        assert_eq!(groups[5].selected, 0); // ↑/↓ + PgUp/PgDn
        assert_eq!(groups[6].selected, 1); // 7 个
    }

    #[test]
    fn 分组菜单包含主题布局且非双拼隐藏键位() {
        let menu = tray_with("double-pinyin").menu();
        let submenus: Vec<&ksni::menu::SubMenu<PliersTray>> = menu
            .iter()
            .filter_map(|item| match item {
                MenuItem::SubMenu(submenu) => Some(submenu),
                _ => None,
            })
            .collect();
        assert_eq!(
            submenus.len(),
            9,
            "关闭二级菜单 + 方案/键位/主题/布局/字体/切换键/翻页键/候选数"
        );
        assert!(
            submenus
                .iter()
                .any(|submenu| submenu.label == "关闭二级菜单"),
            "分组模式要有能收掉子菜单的项"
        );
        assert!(
            submenus
                .iter()
                .any(|submenu| submenu.label == "外观主题：跟随系统（浅色）"),
            "分组菜单应展示当前主题摘要"
        );
        assert!(
            submenus
                .iter()
                .any(|submenu| submenu.label == "候选字体：自动（Noto Sans CJK SC）"),
            "分组菜单应展示当前候选字体摘要"
        );

        // 非双拼时隐藏双拼键位分组
        let full_menu = tray_with("full-pinyin").menu();
        let full_submenus: Vec<&ksni::menu::SubMenu<PliersTray>> = full_menu
            .iter()
            .filter_map(|item| match item {
                MenuItem::SubMenu(submenu) => Some(submenu),
                _ => None,
            })
            .collect();
        assert_eq!(full_submenus.len(), 8, "全拼不占双拼键位一行");
    }

    #[test]
    fn 关闭二级菜单项带一个隐藏子项() {
        // 宿主只对 hasSubmenu 的项走 openSubmenuAtLevel（会先关旧子菜单）；
        // 所以“关闭”项必须带一个隐藏子项，但真正可显示的项是空的。
        let menu = tray_with("double-pinyin").menu();
        let close = menu
            .iter()
            .find_map(|item| match item {
                MenuItem::SubMenu(submenu) if submenu.label == "关闭二级菜单" => {
                    Some(submenu)
                }
                _ => None,
            })
            .expect("分组菜单里要有“关闭二级菜单”");
        assert_eq!(close.submenu.len(), 1);
        match &close.submenu[0] {
            MenuItem::Standard(item) => assert!(!item.visible, "子项必须是隐藏的"),
            _ => panic!("子项应该是个隐藏的 StandardItem"),
        }
    }

    #[test]
    fn 平铺模式不是双拼就不占键位那一组() {
        let menu = flat_tray("full-pinyin").menu();
        assert_eq!(radio_groups(&menu).len(), 6);
    }

    #[test]
    fn 平铺菜单认不出的自定义值不硬指一个预设() {
        let mut tray = flat_tray("double-pinyin");
        tray.snapshot.popup_theme = "nord".into();
        tray.snapshot.toggle = "super+space".into();
        tray.snapshot.page_keys = "comma_period".into();
        tray.snapshot.candidates = 6;
        let menu = tray.menu();
        let groups = radio_groups(&menu);
        assert_eq!(groups[2].selected, 3, "非三项预设主题不硬指跟随系统");
        assert_eq!(groups[4].selected, 3, "自定义切换键不该冒充 Ctrl+空格");
        assert_eq!(groups[5].selected, 4, "自定义翻页键不该冒充默认预设");
        assert_eq!(groups[6].selected, 3, "6 个候选不该冒充 9 个");
    }

    #[test]
    fn 两种菜单都有快捷中英切换和样式开关() {
        for style in ["grouped", "flat"] {
            let mut tray = tray_with("double-pinyin");
            tray.snapshot.menu = style.into();
            let menu = tray.menu();
            let labels: Vec<&str> = menu
                .iter()
                .filter_map(|item| match item {
                    MenuItem::Standard(item) => Some(item.label.as_str()),
                    _ => None,
                })
                .collect();
            let want = if style == "flat" {
                "切换为分组菜单"
            } else {
                "切换为平铺菜单"
            };
            assert!(labels.contains(&want), "{style} 模式缺样式开关");
            assert!(
                labels.contains(&"切换为英文模式"),
                "{style} 模式应包含中英文快捷切换项"
            );
        }
    }

    #[test]
    fn 托盘图标随系统浅色和深色主题切换() {
        let mut tray = tray_with("full-pinyin");
        tray.snapshot.system_theme = SystemColorScheme::Light;
        let light_icon = tray.icon_pixmap();

        tray.snapshot.system_theme = SystemColorScheme::Dark;
        let dark_icon = tray.icon_pixmap();

        assert_ne!(light_icon[0].data, dark_icon[0].data);
        let menu = tray.menu();
        let has_dark_label = menu.iter().any(|item| match item {
            MenuItem::SubMenu(sub) => sub.label == "外观主题：跟随系统（深色）",
            _ => false,
        });
        assert!(has_dark_label, "系统切深色后菜单标题应同步显示深色");
    }
}
