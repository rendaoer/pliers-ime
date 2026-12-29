use super::render::{filter_indices, move_cursor};
use super::*;


fn sample_entries() -> Vec<ListEntry> {
    vec![
        ListEntry {
            label: "输入方案".into(),
            badge: "full-pinyin".into(),
            badge_tone: Tone::Accent,
            summary: "标准全拼".into(),
            search_text: "scheme.kind".into(),
            active: true,
            detail_title: "输入方案".into(),
            detail_lines: vec![],
        },
        ListEntry {
            label: "候选框主题".into(),
            badge: "auto".into(),
            badge_tone: Tone::Normal,
            summary: "跟随系统".into(),
            search_text: "popup.theme".into(),
            active: false,
            detail_title: "候选框主题".into(),
            detail_lines: vec![],
        },
    ]
}

#[test]
fn 过滤支持中文标签和隐藏英文键名() {
    let entries = sample_entries();
    assert_eq!(filter_indices(&entries, ""), vec![0, 1]);
    assert_eq!(filter_indices(&entries, "theme"), vec![1]);
    assert_eq!(filter_indices(&entries, "方案"), vec![0]);
    assert!(filter_indices(&entries, "不存在").is_empty());
}

#[test]
fn 光标上下移动支持绕圈() {
    let visible = vec![0, 1, 2];
    let mut cur = 0;
    move_cursor(&visible, &mut cur, -1);
    assert_eq!(cur, 2);
    move_cursor(&visible, &mut cur, 1);
    assert_eq!(cur, 0);
}
