use super::*;

#[test]
fn 十六进制颜色解析支持四种长度() {
    assert_eq!(parse_hex_color("#fff").unwrap(), [255, 255, 255, 255]);
    assert_eq!(parse_hex_color("#0f8a").unwrap(), [0, 255, 136, 170]);
    assert_eq!(
        parse_hex_color("#1e1e2e").unwrap(),
        [0x1E, 0x1E, 0x2E, 0xFF]
    );
    assert_eq!(
        parse_hex_color("#1e1e2ef2").unwrap(),
        [0x1E, 0x1E, 0x2E, 0xF2]
    );
    assert!(parse_hex_color("#zzzzzz").is_err());
    assert!(parse_hex_color("#12").is_err());
}

#[test]
fn 皮肤模板解析合法且支持继承和内联覆盖() {
    let dir = std::env::temp_dir().join(format!("pliers-skin-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("neon.toml");
    std::fs::write(&file, skin_template("neon", "nord", PopupLayout::Vertical)).unwrap();

    let mut popup = PopupConfig {
        theme: file.display().to_string(),
        ..PopupConfig::default()
    };
    popup.colors.sel_bg = Some("#ff00aa".to_string());
    popup.radius = Some(14.0);

    let resolved = resolve(&popup).unwrap();
    assert_eq!(resolved.name, "neon");
    assert_eq!(resolved.layout, PopupLayout::Vertical);
    assert!(resolved.show_preedit);
    assert_eq!(resolved.radius, 14.0);
    assert_eq!(resolved.colors.sel_bg, [0xFF, 0x00, 0xAA, 0xFF]);
    assert_eq!(resolved.colors.bg, SkinColors::nord().bg);
    assert_eq!(resolved.source_path, Some(file));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_主题支持自定义浅色与深色皮肤组合() {
    let popup = PopupConfig {
        theme: "auto".to_string(),
        theme_light: Some("catppuccin-latte".to_string()),
        theme_dark: Some("catppuccin-mocha".to_string()),
        shadow: Some(true),
        preedit_pinyin: Some(true),
        ..PopupConfig::default()
    };
    let light = resolve_with_system(&popup, SystemColorScheme::Light).unwrap();
    let dark = resolve_with_system(&popup, SystemColorScheme::Dark).unwrap();
    assert_eq!(light.name, "catppuccin-latte");
    assert_eq!(dark.name, "catppuccin-mocha");
    assert!(light.shadow && light.preedit_pinyin);
    assert!(dark.shadow && dark.preedit_pinyin);
}
