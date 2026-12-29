//! 托盘右键菜单构建（输入方案、双拼键位、候选框主题/布局/字体、快捷键与开关）及展示标签辅助。

use std::sync::Arc;

use ksni::menu::{CheckmarkItem, MenuItem, RadioGroup, RadioItem, StandardItem, Submenu};
use pliers_engine::skin;

use super::{CHINESE, ENGLISH, PliersTray, Snapshot, fire, save};

/// 顶部快捷中英文切换项
pub(super) fn mode_toggle_item(s: &Snapshot) -> MenuItem<PliersTray> {
    let (label, enabled) = match s.mode {
        CHINESE => ("切换为英文模式", true),
        ENGLISH => ("切换为中文模式", true),
        _ => ("切换中英文", false),
    };
    StandardItem {
        label: label.into(),
        enabled,
        activate: Box::new(|tray: &mut PliersTray, _| {
            tray.toggle_mode();
        }),
        ..Default::default()
    }
    .into()
}

/// 分组子菜单：紧凑整洁；保留「关闭二级菜单」以兼容 Noctalia 的向下展开弹层
pub(super) fn grouped_items(
    s: &Snapshot,
    font_choices: &Arc<Vec<String>>,
) -> Vec<MenuItem<PliersTray>> {
    let mut items: Vec<MenuItem<PliersTray>> = vec![
        // Noctalia 里任何“叶子项”点下去都会关掉整个菜单；所以这个“关闭”项得
        // 做成一个带隐藏子项的 Submenu：点击时宿主走 openSubmenuAtLevel(0, ...)，
        // 先把已经打开的子菜单收掉，再发现这层没有可显示的子项，就不会再开新的。
        // 它必须放在所有分组**上面**：子菜单是从分组行往下弹的，放在下面会被盖住。
        Submenu {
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
        Submenu {
            label: format!("输入方案：{}", scheme_label(s)),
            submenu: vec![scheme_radio(s)],
            ..Default::default()
        }
        .into(),
    ];

    // 仅双拼时展示键位分组，避免全拼/五笔时灰占一行
    if s.kind == "double-pinyin" {
        items.push(
            Submenu {
                label: format!("双拼键位：{}", layout_label(&s.layout)),
                submenu: vec![layout_radio(s)],
                ..Default::default()
            }
            .into(),
        );
    }

    items.push(
        Submenu {
            label: format!("外观主题：{}", theme_summary(s)),
            submenu: vec![theme_radio(s)],
            ..Default::default()
        }
        .into(),
    );
    items.push(
        Submenu {
            label: format!("候选布局：{}", popup_layout_label(&s.popup_layout)),
            submenu: vec![popup_layout_radio(s)],
            ..Default::default()
        }
        .into(),
    );
    if !font_choices.is_empty() {
        items.push(
            Submenu {
                label: format!("候选字体：{}", font_summary(s)),
                submenu: vec![popup_font_radio(s, Arc::clone(font_choices))],
                ..Default::default()
            }
            .into(),
        );
    }
    items.push(
        Submenu {
            label: format!("中英切换键：{}", toggle_label(&s.toggle)),
            submenu: vec![toggle_radio(s)],
            ..Default::default()
        }
        .into(),
    );
    items.push(
        Submenu {
            label: format!("候选翻页键：{}", page_keys_label(&s.page_keys)),
            submenu: vec![page_keys_radio(s)],
            ..Default::default()
        }
        .into(),
    );
    items.push(
        Submenu {
            label: format!("候选个数：{} 个", s.candidates),
            submenu: vec![candidates_radio(s)],
            ..Default::default()
        }
        .into(),
    );

    items
}

/// 输入方案单选组
fn scheme_radio(s: &Snapshot) -> MenuItem<PliersTray> {
    RadioGroup {
        selected: kind_index(&s.kind),
        select: Box::new(|tray: &mut PliersTray, index: usize, _| {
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
        select: Box::new(|tray: &mut PliersTray, index: usize, _| {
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
pub(super) const FULL_THEME_KEYS: &[&str] = &[
    "auto",
    "light",
    "dark",
    "catppuccin-latte",
    "catppuccin-mocha",
    "nord",
    "tokyo-night",
    "gruvbox-dark",
];

/// 外观主题单选组
fn theme_radio(s: &Snapshot) -> MenuItem<PliersTray> {
    let keys = FULL_THEME_KEYS;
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
        select: Box::new(move |tray: &mut PliersTray, index: usize, _| {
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
        select: Box::new(|tray: &mut PliersTray, index: usize, _| {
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
        select: Box::new(move |tray: &mut PliersTray, index: usize, _| {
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
        select: Box::new(|tray: &mut PliersTray, index: usize, _| {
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
        select: Box::new(|tray: &mut PliersTray, index: usize, _| {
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
        select: Box::new(|tray: &mut PliersTray, index: usize, _| {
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

/// 常用功能开关区
pub(super) fn switch_items(s: &Snapshot) -> Vec<MenuItem<PliersTray>> {
    vec![
        CheckmarkItem {
            label: "整句候选".into(),
            checked: s.sentence,
            enabled: s.kind != "wubi" && s.kind != "custom",
            activate: Box::new(|tray: &mut PliersTray, _| {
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
            activate: Box::new(|tray: &mut PliersTray, _| {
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
            activate: Box::new(|tray: &mut PliersTray, _| {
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
            activate: Box::new(|tray: &mut PliersTray, _| {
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
            activate: Box::new(|tray: &mut PliersTray, _| {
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
            activate: Box::new(|tray: &mut PliersTray, _| {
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
            activate: Box::new(|tray: &mut PliersTray, _| {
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
            activate: Box::new(|tray: &mut PliersTray, _| {
                let next = !tray.snapshot.indicator;
                tray.snapshot.indicator = next;
                save(tray, format!("engine.indicator {next}"));
            }),
            ..Default::default()
        }
        .into(),
    ]
}

/// 底部工具区：重新读配置
pub(super) fn footer_items() -> Vec<MenuItem<PliersTray>> {
    vec![
        StandardItem {
            label: "重新读配置".into(),
            activate: Box::new(|tray: &mut PliersTray, _| {
                fire(tray.socket.clone(), "reload");
            }),
            ..Default::default()
        }
        .into(),
    ]
}

pub(super) fn scheme_label(s: &Snapshot) -> String {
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

pub(super) fn layout_label(layout: &str) -> &'static str {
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

pub(super) fn theme_summary(s: &Snapshot) -> String {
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
pub(super) fn discover_tray_fonts() -> Vec<String> {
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

pub(super) fn toggle_label(toggle: &str) -> &'static str {
    match toggle {
        "ctrl+space" => "Ctrl+空格",
        "shift" => "轻按 Shift",
        "ctrl+space,shift" => "两个都要",
        "" => "无",
        _ => "自定义",
    }
}

pub(super) fn page_keys_label(keys: &str) -> &'static str {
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

pub(super) fn layout_index(layout: &str) -> usize {
    match layout {
        "natural" => 0,
        "flypy" => 1,
        "mspy" => 2,
        _ => 3,
    }
}

pub(super) fn theme_index(theme: &str, keys: &[&str]) -> usize {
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

pub(super) fn popup_layout_index(layout: &str) -> usize {
    match layout {
        "horizontal" | "" => 0,
        "vertical" => 1,
        _ => 2,
    }
}

pub(super) fn toggle_index(toggle: &str) -> usize {
    match toggle {
        "ctrl+space" => 0,
        "shift" => 1,
        "ctrl+space,shift" => 2,
        _ => 3,
    }
}

pub(super) fn page_keys_index(keys: &str) -> usize {
    match keys {
        "arrows,page" | "page,arrows" => 0,
        "arrows,page,tab" | "arrows,tab,page" | "page,arrows,tab" => 1,
        "page,tab" | "tab,page" => 2,
        "arrows,page,minus_equal" | "arrows,page,tab,minus_equal" => 3,
        _ => 4,
    }
}

pub(super) fn candidates_index(count: usize) -> usize {
    match count {
        5 => 0,
        7 => 1,
        9 => 2,
        _ => 3,
    }
}
