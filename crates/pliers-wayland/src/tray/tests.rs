use ksni::menu::RadioGroup;

use super::icon::{GlyphSet, to_icon};
use super::menu::FULL_THEME_KEYS;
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
        font_choices: Arc::new(vec!["Noto Sans CJK SC".into(), "Noto Serif CJK SC".into()]),
        socket: PathBuf::new(),
    }
}

fn submenu_radio_groups(menu: &[MenuItem<PliersTray>]) -> Vec<(&str, &RadioGroup<PliersTray>)> {
    menu.iter()
        .filter_map(|item| match item {
            MenuItem::Submenu(sub) => sub.submenu.iter().find_map(|child| match child {
                MenuItem::RadioGroup(group) => Some((sub.label.as_str(), group)),
                _ => None,
            }),
            _ => None,
        })
        .collect()
}

#[test]
fn 分组菜单包含主题布局字体且非双拼隐藏键位() {
    let menu = tray_with("double-pinyin").menu();
    let submenus: Vec<&ksni::menu::Submenu<PliersTray>> = menu
        .iter()
        .filter_map(|item| match item {
            MenuItem::Submenu(submenu) => Some(submenu),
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
    let full_submenus: Vec<&ksni::menu::Submenu<PliersTray>> = full_menu
        .iter()
        .filter_map(|item| match item {
            MenuItem::Submenu(submenu) => Some(submenu),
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
            MenuItem::Submenu(submenu) if submenu.label == "关闭二级菜单" => Some(submenu),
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
fn 认不出的自定义值不硬指一个预设() {
    let mut tray = tray_with("double-pinyin");
    tray.snapshot.popup_theme = "custom-skin".into();
    tray.snapshot.toggle = "super+space".into();
    tray.snapshot.page_keys = "comma_period".into();
    tray.snapshot.candidates = 6;
    let menu = tray.menu();
    let groups = submenu_radio_groups(&menu);
    let find = |prefix: &str| {
        groups
            .iter()
            .find(|(label, _)| label.starts_with(prefix))
            .map(|(_, g)| *g)
            .unwrap()
    };
    assert_eq!(find("外观主题").selected, FULL_THEME_KEYS.len());
    assert_eq!(
        find("中英切换键").selected,
        3,
        "自定义切换键不该冒充 Ctrl+空格"
    );
    assert_eq!(
        find("候选翻页键").selected,
        4,
        "自定义翻页键不该冒充默认预设"
    );
    assert_eq!(find("候选个数").selected, 3, "6 个候选不该冒充 9 个");
}

#[test]
fn 菜单保留快捷中英切换且不含平铺样式开关() {
    let tray = tray_with("double-pinyin");
    let menu = tray.menu();
    let labels: Vec<&str> = menu
        .iter()
        .filter_map(|item| match item {
            MenuItem::Standard(item) => Some(item.label.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        labels.contains(&"切换为英文模式"),
        "菜单应包含中英文快捷切换项"
    );
    assert!(
        !labels
            .iter()
            .any(|l| l.contains("平铺") || l.contains("分组")),
        "菜单不应再展示平铺/分组样式切换项：{labels:?}"
    );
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
        MenuItem::Submenu(sub) => sub.label == "外观主题：跟随系统（深色）",
        _ => false,
    });
    assert!(has_dark_label, "系统切深色后菜单标题应同步显示深色");
}
