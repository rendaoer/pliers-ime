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

#[test]
fn 配置分类记住位置且全局搜索不重复不改变原选择() {
    let fields = crate::client::fields_from_config(&pliers_engine::Config::default());
    let entries = crate::config_cmd::build_entries(&fields);
    let mut nav = crate::config_cmd::navigation();
    assert_eq!(nav.active_name(), "常用");
    let common = nav.visible(&entries);
    assert_eq!(common.len(), 8);
    move_cursor(&common, nav.cursor(), 5);
    assert_eq!(entries[*nav.cursor()].label, "一页候选数");

    nav.switch(-1);
    assert_eq!(nav.active_name(), "高级");
    let advanced = nav.visible(&entries);
    assert_eq!(advanced.last(), Some(&(entries.len() - 1)));
    move_cursor(&advanced, nav.cursor(), 1);
    let original = *nav.cursor();

    nav.searching = true;
    assert_eq!(nav.visible(&entries).len(), entries.len());
    nav.query = "dict.max_candidates".into();
    nav.searching = false;
    assert_eq!(nav.visible(&entries), [common[5]]);
    nav.query = "engine.quick_pick".into();
    let found = nav.visible(&entries);
    assert_eq!(found.len(), 1);
    assert!(!common.contains(&found[0]) && !advanced.contains(&found[0]));
    *nav.cursor() = found[0];
    nav.query = "不存在的配置".into();
    assert!(nav.visible(&entries).is_empty());
    nav.query.clear();
    assert_eq!(*nav.cursor(), original);
    nav.switch(1);
    assert_eq!(*nav.cursor(), common[5]);
}

#[test]
fn 宽窄终端首页只显示常用项并保留快捷键提示() {
    for width in [48, 80, 114] {
        let buf = crate::preview_config_tui(width, 24);
        let text: String = buf.content.iter().map(|cell| cell.symbol()).collect();
        // ratatui 为宽字符保留第二个单元格。
        let compact = text.replace(' ', "");
        assert!(compact.contains("常用·8项"));
        assert!(compact.contains("候选框字号"));
        assert!(compact.contains("scheme.kind"));
        assert!(!compact.contains("拼音词库文件"));
        assert!(compact.contains("←→分类"));
        assert!(compact.contains("q退出"));
    }
}
