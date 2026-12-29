use super::*;

fn temp_packs(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pliers-packs-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn 官方词包注册表完整且英文包内置兜底非空() {
    assert!(find_spec("cn-base").is_some());
    assert!(find_spec("cn-ext").is_some());
    assert!(find_spec("cn-tencent").is_some());
    assert!(find_spec("cn-emoji").is_some());
    assert!(find_spec("en-os").is_some());
    assert!(find_spec("en-dev").is_some());
    assert!(find_spec("en-ai").is_some());
    assert!(find_spec("en-acronyms").is_some());
    for spec in CATALOG.iter().filter(|s| s.kind == PackKind::English) {
        let text = spec.builtin_text.expect("英文官方词包应自带内置兜底");
        assert!(
            !english::parse_list(text).is_empty(),
            "{} 不该为空",
            spec.id
        );
    }
    let emoji_spec = find_spec("cn-emoji").expect("应包含 cn-emoji");
    let dir = temp_packs("emoji");
    let (dest, cnt) = install_builtin_pinyin_pack(&dir, emoji_spec).unwrap();
    assert!(dest.is_file());
    assert!(cnt >= 200, "内置表情词包应包含足够多的常用表情，实际 {cnt}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 导入自定义中文与英文词包并按配置过滤() {
    let dir = temp_packs("import");
    let en_src = dir.join("my_en.txt");
    std::fs::write(&en_src, "# custom\nMyTool\nSuperApp\n").unwrap();
    let (en_dest, en_cnt) = import_english_pack(&dir, "my-en", &en_src).unwrap();
    assert_eq!(en_cnt, 2);
    assert!(en_dest.is_file());

    let cn_src = dir.join("my_cn.dict.yaml");
    std::fs::write(
        &cn_src,
        "---\nname: test\n...\n钳子输入法\tqian zi shu ru fa\t5000\n测试词\tce shi ci\t2000\n",
    )
    .unwrap();
    let (cn_dest, cn_cnt) = import_pinyin_pack(&dir, "my-cn", &[cn_src]).unwrap();
    assert_eq!(cn_cnt, 2);
    assert!(cn_dest.is_file());
    assert_eq!(count_entries(PackKind::Pinyin, &cn_dest), 2);
    assert_eq!(count_entries(PackKind::English, &en_dest), 2);

    let all_en = active_pack_paths(&dir, PackKind::English, &[]);
    assert_eq!(all_en, std::slice::from_ref(&en_dest));
    let disabled = active_pack_paths(&dir, PackKind::English, &[DISABLED_SENTINEL.into()]);
    assert!(disabled.is_empty(), "none 占位符应显式停用该类全部词包");
    let filtered = active_pack_paths(&dir, PackKind::English, &["nonexistent".into()]);
    assert!(filtered.is_empty());

    // 仅 2 条词的自定义扩展包不是独立主词库，而 cn-wanxiang 路径会被识别为独立主词库
    assert!(!has_standalone_base_pack(std::slice::from_ref(&cn_dest)));
    assert!(has_standalone_base_pack(&[pack_path(
        &dir,
        PackKind::Pinyin,
        "cn-wanxiang"
    )]));
    assert!(!has_standalone_base_pack(&[pack_path(
        &dir,
        PackKind::Pinyin,
        "cn-zhwiki"
    )]));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 非法包名会被拒绝() {
    assert!(validate_id("en-os").is_ok());
    assert!(validate_id("my_pack_1").is_ok());
    assert!(validate_id("../evil").is_err());
    assert!(validate_id("BadCase").is_err());
    assert!(validate_id("").is_err());
}

#[test]
fn 支持万象带声调与辅助码拼音归一化并过滤英文大写码() {
    assert_eq!(
        normalize_pinyin_code("tiáo lái tiáo qù").as_deref(),
        Some("tiao lai tiao qu")
    );
    assert_eq!(
        normalize_pinyin_code("lǚ;ab xíng;cd").as_deref(),
        Some("lv xing")
    );
    assert_eq!(normalize_pinyin_code("qǖ yù").as_deref(), Some("qu yu"));
    // 万象鼻音读音 ń / ńg / ḿ 自动映射为标准可输入的 en / mu（如「嗯」「嗯嗯」「嗯哼」）
    assert_eq!(normalize_pinyin_code("ń").as_deref(), Some("en"));
    assert_eq!(normalize_pinyin_code("ńg ńg").as_deref(), Some("en en"));
    assert_eq!(normalize_pinyin_code("ńg hēng").as_deref(), Some("en heng"));
    assert_eq!(normalize_pinyin_code("ḿ").as_deref(), Some("mu"));
    // zhwiki 中的英文大写条目标记（如 A D N A）应跳过，不误当拼音
    assert_eq!(normalize_pinyin_code("A D N A"), None);
    assert_eq!(normalize_pinyin_code("junding"), None);
}
