use super::icon::{GlyphSet, to_icon};
use super::launch::build_terminal_invocation;
use super::*;

fn one_pixel(b: u8, g: u8, r: u8, a: u8) -> pliers_popup::Image {
    pliers_popup::Image {
        width: 1,
        height: 1,
        logical_width: 1,
        logical_height: 1,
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
    let reply = "OK\tkind=double-pinyin\tlayout=flypy\
                 \tchinese_punctuation=true\ttraditional=true\tlearn=false\
                 \tpopup_theme=auto\tsystem_theme=dark\teffective_theme=dark\
                 \tmode=英";
    let snapshot = Snapshot::parse(reply);
    assert_eq!(snapshot.mode, ENGLISH);
    assert_eq!(snapshot.kind, "double-pinyin");
    assert_eq!(snapshot.layout, "flypy");
    assert!(snapshot.punctuation);
    assert!(snapshot.traditional);
    assert!(!snapshot.learn);
    assert_eq!(snapshot.popup_theme, "auto");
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
            punctuation: true,
            learn: true,
            traditional: false,
            popup_theme: "auto".into(),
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
        socket: PathBuf::from("/run/user/1000/pliers.sock"),
    }
}

#[test]
fn 极简托盘菜单零子菜单且包含高频开关与配置面板入口() {
    let menu = tray_with("double-pinyin").menu();
    // 绝不包含任何 Submenu（彻底去掉层叠弹层与「关闭二级菜单」hack）
    assert!(
        !menu.iter().any(|item| matches!(item, MenuItem::Submenu(_))),
        "极简托盘菜单不应包含二级子菜单"
    );

    let non_sep = menu
        .iter()
        .filter(|item| !matches!(item, MenuItem::Separator))
        .count();
    assert_eq!(non_sep, 7, "顶层菜单应固定为 7 项终极清爽布局");

    let std_labels: Vec<&str> = menu
        .iter()
        .filter_map(|item| match item {
            MenuItem::Standard(s) => Some(s.label.as_str()),
            _ => None,
        })
        .collect();
    assert!(std_labels.contains(&"pliers · 中文 · 双拼·小鹤"));
    assert!(std_labels.contains(&"切换为英文模式"));
    assert!(std_labels.contains(&"打开管理面板…"));
    assert!(std_labels.contains(&"重新加载配置"));

    let check_labels: Vec<&str> = menu
        .iter()
        .filter_map(|item| match item {
            MenuItem::Checkmark(c) => Some(c.label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        check_labels,
        vec!["中文标点", "繁体输出", "隐私模式（暂停学习）"]
    );
}

#[test]
fn 托盘图标与提示随系统浅色和深色主题切换() {
    let mut tray = tray_with("full-pinyin");
    tray.snapshot.system_theme = SystemColorScheme::Light;
    let light_icon = tray.icon_pixmap();
    assert!(tray.tool_tip().description.contains("跟随系统（浅色）"));

    tray.snapshot.system_theme = SystemColorScheme::Dark;
    let dark_icon = tray.icon_pixmap();
    assert_ne!(light_icon[0].data, dark_icon[0].data);
    assert!(tray.tool_tip().description.contains("跟随系统（深色）"));
}

#[test]
fn 终端拉起命令按主流终端格式正确拼接() {
    let exe = Path::new("/usr/bin/pliers");
    let args = vec!["--socket".into(), "/tmp/p.sock".into(), "config".into()];

    let (prog, argv) = build_terminal_invocation("xdg-terminal-exec", "pliers 配置", exe, &args);
    assert_eq!(prog, "xdg-terminal-exec");
    assert_eq!(
        argv,
        vec![
            "--app-id=pliers-tui",
            "--title=pliers 配置",
            "--",
            "/usr/bin/pliers",
            "--socket",
            "/tmp/p.sock",
            "config",
        ]
    );

    let (prog, argv) = build_terminal_invocation("foot", "pliers 配置", exe, &args);
    assert_eq!(prog, "foot");
    assert_eq!(argv[..4], ["-a", "pliers-tui", "-T", "pliers 配置"]);

    let (prog, argv) = build_terminal_invocation("ghostty", "pliers 配置", exe, &args);
    assert_eq!(prog, "ghostty");
    assert_eq!(argv[0], "-e");
    assert_eq!(argv[1], "/usr/bin/pliers");

    // 环境变量带附加参数时应正确拆出程序名与前置参数
    let (prog, argv) =
        build_terminal_invocation("ghostty --font-size=13", "pliers 配置", exe, &args);
    assert_eq!(prog, "ghostty");
    assert_eq!(argv[..3], ["--font-size=13", "-e", "/usr/bin/pliers"]);

    let (prog, argv) =
        build_terminal_invocation("wezterm --config font_size=12", "pliers 配置", exe, &args);
    assert_eq!(prog, "wezterm");
    assert_eq!(
        argv[..6],
        [
            "--config",
            "font_size=12",
            "start",
            "--class",
            "pliers-tui",
            "--"
        ]
    );
}

#[test]
fn 托盘信箱高频连推时始终保留最新帧不丢末帧() {
    let mailbox = Arc::new((
        Mutex::new(Mailbox {
            latest: None,
            closed: false,
        }),
        Condvar::new(),
    ));
    let handle = TrayHandle {
        mailbox: Arc::clone(&mailbox),
    };
    for i in 0..20 {
        handle.push_status(&format!(
            "OK\tmode={}",
            if i % 2 == 0 { "中" } else { "英" }
        ));
    }
    let last = mailbox.0.lock().unwrap().latest.take();
    assert_eq!(last.as_deref(), Some("OK\tmode=英"));

    drop(handle);
    assert!(mailbox.0.lock().unwrap().closed);
}
