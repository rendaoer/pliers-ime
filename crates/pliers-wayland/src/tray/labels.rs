//! 托盘图标与菜单状态展示文案辅助。

use pliers_engine::skin;

use super::Snapshot;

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

pub(super) fn theme_name_label(theme: &str) -> &str {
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
