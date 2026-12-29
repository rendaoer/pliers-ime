//! 托盘菜单展示文案、单选索引映射与系统可用中文字体发现。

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

pub(super) fn popup_layout_label(layout: &str) -> &'static str {
    match layout {
        "vertical" => "竖排",
        _ => "横排",
    }
}

pub(super) fn font_summary(s: &Snapshot) -> String {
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
pub(super) fn kind_index(kind: &str) -> usize {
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
