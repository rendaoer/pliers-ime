//! 只定义全屏面板的浏览顺序。编辑、搜索和行式菜单仍以 SETTINGS 原索引为准。
use super::ACTIONS;
use crate::{settings::SETTINGS, tui::ListNav};

const GROUPS: &[(&str, &[&str])] = &[
    (
        "常用",
        &[
            "scheme.kind",
            "engine.toggle_keys",
            "engine.auto_english_purpose",
            "engine.chinese_punctuation",
            "engine.learn",
            "dict.max_candidates",
            "popup.theme",
            "popup.font_size",
        ],
    ),
    (
        "输入",
        &[
            "scheme.kind",
            "scheme.layout",
            "scheme.sentence",
            "scheme.typo_correct",
            "scheme.fuzzy",
            "engine.aux_code",
            "engine.traditional",
            "engine.calculator",
            "engine.quick_symbol",
        ],
    ),
    (
        "按键",
        &[
            "engine.toggle_keys",
            "engine.shift_tap_ms",
            "engine.page_keys",
            "engine.left_right",
            "engine.quick_pick",
            "engine.bracket_pick",
        ],
    ),
    (
        "中英文",
        &[
            "engine.start_mode",
            "engine.indicator",
            "engine.auto_english_purpose",
            "engine.chinese_punctuation",
            "english.enabled",
            "english.limit",
            "engine.capital_english",
            "engine.auto_space",
        ],
    ),
    (
        "候选框",
        &[
            "dict.max_candidates",
            "dict.pool_size",
            "engine.predict",
            "engine.learn",
            "popup.layout",
            "popup.show_preedit",
            "popup.preedit_pinyin",
        ],
    ),
    (
        "外观",
        &[
            "popup.theme",
            "popup.theme_light",
            "popup.theme_dark",
            "popup.font",
            "popup.font_size",
            "popup.shadow",
        ],
    ),
    (
        "词库",
        &[
            "dict.packs",
            "english.packs",
            "english.extra",
            "engine.snippets",
            "engine.aux_table",
            "scheme.name",
        ],
    ),
    (
        "高级",
        &[
            "dict.path",
            "dict.wubi_path",
            "english.path",
            "dict.user_path",
        ],
    ),
];

pub(crate) fn navigation() -> ListNav {
    let mut nav = ListNav::default();
    for &(name, keys) in GROUPS {
        let mut rows: Vec<_> = keys
            .iter()
            .map(|key| {
                SETTINGS
                    .iter()
                    .position(|s| s.key == *key)
                    .expect("分类中存在未知配置项")
            })
            .collect();
        if name == "高级" {
            rows.extend(SETTINGS.len()..SETTINGS.len() + ACTIONS.len());
        }
        nav.add_group(name, rows);
    }
    nav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 分类覆盖所有设置且仅常用项有快捷入口() {
        let mut keys: Vec<_> = GROUPS[1..]
            .iter()
            .flat_map(|(_, keys)| keys.iter().copied())
            .collect();
        keys.sort_unstable();
        let mut all: Vec<_> = SETTINGS.iter().map(|s| s.key).collect();
        all.sort_unstable();
        assert_eq!(keys, all);
        assert_eq!(GROUPS[0].1.len(), 8);
        assert_eq!(GROUPS[0].1[5], "dict.max_candidates");
        for key in GROUPS[0].1 {
            assert!(keys.contains(key));
        }
    }
}
