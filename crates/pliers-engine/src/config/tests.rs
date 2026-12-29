use std::path::Path;

use super::paths::expand_with_home;
use super::*;
use crate::Mode;
use crate::scheme::Layout;
use crate::skin::SystemColorScheme;

#[test]
fn 只读或符号链接的配置被认出来() {
    let dir = std::env::temp_dir().join(format!("pliers-ro-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 不存在的文件：可写（写的时候会新建）
    let missing = dir.join("missing.toml");
    assert!(!config_is_read_only(&missing));

    // 普通可写文件
    let writable = dir.join("writable.toml");
    std::fs::write(&writable, "x").unwrap();
    assert!(!config_is_read_only(&writable));

    // 只读（444）文件
    let readonly = dir.join("readonly.toml");
    std::fs::write(&readonly, "x").unwrap();
    let mut perms = std::fs::metadata(&readonly).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&readonly, perms).unwrap();
    assert!(config_is_read_only(&readonly));

    // 符号链接（Nix/Hjem 生成的配置就是指向只读 store 的 symlink）
    #[cfg(unix)]
    {
        let link = dir.join("link.toml");
        std::os::unix::fs::symlink(&writable, &link).unwrap();
        assert!(config_is_read_only(&link));
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 在线改方案_换_kind_会带走键位和整句开关() {
    let mut config = Config::default();
    config.set("scheme.kind", "double-pinyin").unwrap();
    config.set("scheme.layout", "flypy").unwrap();
    config.set("scheme.sentence", "false").unwrap();
    assert!(matches!(
        &config.scheme,
        SchemeConfig::DoublePinyin { layout, sentence, .. } if layout == "flypy" && !*sentence
    ));

    // 切到全拼再切回双拼：键位和整句开关都还在，不用重设
    config.set("scheme.kind", "full-pinyin").unwrap();
    assert!(matches!(
        config.scheme,
        SchemeConfig::FullPinyin {
            sentence: false,
            ..
        }
    ));
    config.set("scheme.kind", "double-pinyin").unwrap();
    assert!(matches!(
        &config.scheme,
        SchemeConfig::DoublePinyin { layout, sentence, .. } if layout == "flypy" && !*sentence
    ));
}

#[test]
fn 码表库跟拼音词库是两个文件() {
    // 默认名字跟 wubi.db / english.db 一个命名法：文件名就是种类
    assert!(
        default_dict_path().ends_with("pinyin.db"),
        "{:?}",
        default_dict_path()
    );
    assert!(default_wubi_path().ends_with("wubi.db"));
    assert_ne!(default_dict_path(), default_wubi_path());

    // 下面都用显式路径 —— 默认路径在开发机上可能真有库，测试不该去碰它
    let mut config = Config::default();
    config.set("dict.path", "/tmp/我的拼音库.db").unwrap();
    config.set("dict.wubi_path", "/tmp/我的五笔.db").unwrap();
    assert_eq!(
        config.dict_path(),
        std::path::PathBuf::from("/tmp/我的拼音库.db")
    );
    assert_eq!(
        config.wubi_path(),
        std::path::PathBuf::from("/tmp/我的五笔.db")
    );
    assert_ne!(config.dict_path(), config.wubi_path());
    assert!(config.set("dict.wubi_path", "   ").is_err(), "空的路径不认");
}

#[test]
fn 换到五笔就开码表库() {
    let mut config = Config::default();
    // 显式路径：别让测试顺着默认路径去看（更别去动）开发机上那份真库
    config.set("dict.path", "/tmp/拼音.db").unwrap();
    config.set("dict.wubi_path", "/tmp/五笔.db").unwrap();
    for kind in ["full-pinyin", "double-pinyin"] {
        config.set("scheme.kind", kind).unwrap();
        assert_eq!(config.active_dict_path(), config.dict_path(), "{kind}");
    }
    config.set("scheme.kind", "wubi").unwrap();
    assert_eq!(config.active_dict_path(), config.wubi_path());
}

#[test]
fn 老名字的词库会自动改名过来() {
    let dir = std::env::temp_dir().join(format!("pliers-rename-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // 老名字（dict.db）那份在、新名字（pinyin.db）那份不在：问路径时就该改名过来，
    // 连 sha256 小抄一起搬 —— 不然 pliers update 会白下 27 MB
    std::fs::write(dir.join("dict.db"), "假装是个库").unwrap();
    std::fs::write(dir.join("dict.db.asset-sha256"), "abc\n").unwrap();

    let mut config = Config::default();
    let want = dir.join("pinyin.db");
    config
        .set("dict.path", &want.display().to_string())
        .unwrap();
    assert_eq!(config.dict_path(), want);
    assert!(want.exists(), "老名字那份该被改名成新名字");
    assert!(!dir.join("dict.db").exists(), "老名字不该留着");
    assert_eq!(
        std::fs::read_to_string(dir.join("pinyin.db.asset-sha256")).unwrap(),
        "abc\n"
    );

    // 只做一次：再问还是它，也不会把别的东西搬来搬去
    assert_eq!(config.dict_path(), want);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 在线改配置_值不对就报错而且不改动() {
    let mut config = Config::default();
    assert!(
        config
            .set("scheme.layout", "flpy")
            .unwrap_err()
            .contains("flypy")
    );
    assert!(config.set("dict.max_candidates", "99").is_err());
    assert!(config.set("dict.max_candidates", "x").is_err());
    assert!(
        config.set("dict.pool_size", "3").is_err(),
        "池子比一页小，翻页就翻不动了"
    );
    assert!(config.set("engine.toggle_keys", "ctrl+alt").is_err());
    assert!(config.set("engine.indicator", "maybe").is_err());
    assert!(config.set("engine.start_mode", "火星文").is_err());
    assert!(
        config
            .set("nosuch.key", "1")
            .unwrap_err()
            .contains("不认识的配置项")
    );
    // 报错的那几项都没生效
    assert_eq!(config.dict.max_candidates, 7);
    assert_eq!(config.dict.pool_size, 90);
}

#[test]
fn 在线改配置_词库和开关() {
    let mut config = Config::default();
    config.set("dict.path", "/tmp/别的库.db").unwrap();
    config.set("dict.max_candidates", "5").unwrap();
    config.set("dict.pool_size", "50").unwrap();
    config
        .set("engine.toggle_keys", "ctrl+space, shift")
        .unwrap();
    config.set("engine.indicator", "off").unwrap();
    config.set("engine.chinese_punctuation", "off").unwrap();
    config.set("engine.start_mode", "english").unwrap();
    assert_eq!(config.dict.path, "/tmp/别的库.db");
    assert_eq!(config.dict.max_candidates, 5);
    assert_eq!(config.dict.pool_size, 50);
    assert_eq!(config.engine.toggle_keys, ["ctrl+space", "shift"]);
    assert!(!config.engine.indicator);
    assert!(!config.engine.chinese_punctuation);
    assert_eq!(config.engine.start_mode, Mode::English);
}

#[test]
fn 在线改配置_英文候选() {
    let mut config = Config::default();
    // 默认是开着的，一次 5 个，词表指向数据目录里那个文件
    let settings = config.settings().unwrap();
    assert!(settings.english);
    assert_eq!(settings.english_limit, 5);
    assert_eq!(
        settings.english_path.unwrap(),
        default_english_path(),
        "默认词表是独立那个文件"
    );
    assert!(settings.english_extra.is_none());

    config.set("english.enabled", "off").unwrap();
    config.set("english.limit", "3").unwrap();
    config.set("english.path", "~/words.txt").unwrap();
    config.set("english.extra", "~/my-words.txt").unwrap();
    let settings = config.settings().unwrap();
    assert!(!settings.english);
    assert_eq!(settings.english_limit, 3);
    // `~` 要展开（词表路径跟词库路径一个规矩）
    for path in [
        settings.english_path.clone().unwrap(),
        settings.english_extra.clone().unwrap(),
    ] {
        assert!(!path.to_string_lossy().starts_with('~'), "{path:?}");
    }

    // 词表路径不能空（想清掉就删文件）；自己加词那份清空 = 不加
    assert!(config.set("english.path", "").is_err());
    config.set("english.extra", "").unwrap();
    assert!(config.settings().unwrap().english_extra.is_none());

    // 个数得是 1-9
    assert!(config.set("english.limit", "0").is_err());
    assert!(config.set("english.limit", "99").is_err());
    assert_eq!(config.english.limit, 3, "报错了就不该改动");
}

#[test]
fn 写回配置文件_注释和别的项都留着() {
    let path = std::env::temp_dir().join(format!(
        "pliers-config-test-{}-{:?}.toml",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(
        &path,
        "# 我手写的注释\n[scheme]\nkind = \"full-pinyin\"   # 行尾也要留着\n\n[dict]\nmax_candidates = 9\n",
    )
    .unwrap();

    write_setting(&path, "scheme.kind", "double-pinyin").unwrap();
    write_setting(&path, "scheme.layout", "flypy").unwrap();
    write_setting(&path, "dict.max_candidates", "5").unwrap();
    write_setting(&path, "engine.toggle_keys", "ctrl+space,shift").unwrap();
    // 英文候选这几项：开关要写成 true/false、个数要写成整数（写成字符串下次就读不了）
    write_setting(&path, "english.enabled", "false").unwrap();
    write_setting(&path, "english.limit", "3").unwrap();
    write_setting(&path, "english.path", "~/words.txt").unwrap();

    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("# 我手写的注释"), "注释没了：\n{text}");
    assert!(text.contains("# 行尾也要留着"), "行尾注释没了：\n{text}");
    let config = Config::parse(&text).unwrap();
    assert!(matches!(
        &config.scheme,
        SchemeConfig::DoublePinyin { layout, .. } if layout == "flypy"
    ));
    assert_eq!(config.dict.max_candidates, 5);
    assert_eq!(config.engine.toggle_keys, ["ctrl+space", "shift"]);
    assert!(!config.english.enabled);
    assert_eq!(config.english.limit, 3);
    assert_eq!(config.english.path, "~/words.txt");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn 写回配置文件_值和项都要先验过() {
    let path = std::env::temp_dir().join(format!(
        "pliers-config-test-bad-{}-{:?}.toml",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_file(&path);
    assert!(write_setting(&path, "scheme.layout", "flpy").is_err());
    assert!(write_setting(&path, "nosuch.key", "1").is_err());
    assert!(!path.exists(), "验不过就不该写文件");
}

#[test]
fn 在线改配置_码表才有名字() {
    let mut config = Config::default();
    assert!(config.set("scheme.name", "wubi").is_err(), "全拼没有码表名");
    config.set("scheme.kind", "wubi").unwrap();
    assert!(matches!(&config.scheme, SchemeConfig::Wubi { name, .. } if name == "wubi"));
    config.set("scheme.name", "cangjie").unwrap();
    assert!(matches!(&config.scheme, SchemeConfig::Wubi { name, .. } if name == "cangjie"));
    assert!(
        config.set("scheme.layout", "flypy").is_err(),
        "码表没有键位"
    );
}

#[test]
fn 默认就是全拼() {
    let config = Config::parse("").unwrap();
    assert!(matches!(config.scheme, SchemeConfig::FullPinyin { .. }));
    assert_eq!(config.dict.max_candidates, 7);
    assert_eq!(config.popup.theme, "auto");
}

#[test]
fn 能配双拼() {
    let config = Config::parse(
        r#"
        [scheme]
        kind = "double-pinyin"
        layout = "flypy"

        [dict]
        max_candidates = 5
        path = "/tmp/x.db"
        "#,
    )
    .unwrap();
    match &config.scheme {
        SchemeConfig::DoublePinyin { layout, .. } => assert_eq!(layout, "flypy"),
        other => panic!("{other:?}"),
    }
    assert_eq!(config.dict.max_candidates, 5);
    assert_eq!(config.dict_path(), Path::new("/tmp/x.db"));
}

#[test]
fn 双拼键位可以自己加() {
    let dict = crate::dict::testing::sample_dict();
    let config = Config::parse(
        r#"
        [scheme]
        kind = "double-pinyin"
        layout = "natural"

        [scheme.keys]
        ao = "c"
        "#,
    )
    .unwrap();
    match &config.scheme {
        SchemeConfig::DoublePinyin { keys, .. } => assert_eq!(keys["ao"], "c"),
        other => panic!("{other:?}"),
    }
    // 能建出来就说明键位是完整的（不完整会报错）
    assert!(config.build_scheme(&dict).is_ok());
}

#[test]
fn 键位从零写也行() {
    let dict = crate::dict::testing::sample_dict();
    // 一套完整的自定义键位（这里直接抄自然码，证明"从零写"这条路是通的）
    let mut keys = String::new();
    for (finals, key) in [
        ("zh", 'v'),
        ("ch", 'i'),
        ("sh", 'u'),
        ("iang", 'd'),
        ("uang", 'd'),
        ("iong", 's'),
        ("ing", 'y'),
        ("uan", 'r'),
        ("van", 'r'),
        ("iao", 'c'),
        ("ian", 'm'),
        ("ang", 'h'),
        ("eng", 'g'),
        ("ong", 's'),
        ("uai", 'y'),
        ("iu", 'q'),
        ("ia", 'w'),
        ("ua", 'w'),
        ("ve", 't'),
        ("ue", 't'),
        ("uo", 'o'),
        ("un", 'p'),
        ("vn", 'p'),
        ("en", 'f'),
        ("an", 'j'),
        ("ao", 'k'),
        ("ai", 'l'),
        ("ei", 'z'),
        ("ie", 'x'),
        ("ui", 'v'),
        ("ou", 'b'),
        ("in", 'n'),
    ] {
        keys.push_str(&format!("{finals} = \"{key}\"\n"));
    }
    let config = Config::parse(&format!(
        "[scheme]\nkind = \"double-pinyin\"\nlayout = \"none\"\n[scheme.keys]\n{keys}"
    ))
    .unwrap();
    assert!(config.build_scheme(&dict).is_ok());
}

#[test]
fn 键位漏了韵母会在启动时说不清哪里错() {
    let dict = crate::dict::testing::sample_dict();
    let config = Config::parse(
        "[scheme]\nkind = \"double-pinyin\"\nlayout = \"none\"\n[scheme.keys]\nzh = \"v\"\n",
    )
    .unwrap();
    let message = match config.build_scheme(&dict) {
        Ok(_) => panic!("键位不完整就该报错"),
        Err(e) => e.to_string(),
    };
    assert!(message.contains("缺韵母"), "{message}");
    assert!(
        message.contains("scheme.keys"),
        "错误信息要指出改哪儿：{message}"
    );
    assert!(
        message.contains("ai") || message.contains("ao"),
        "要说清缺哪个：{message}"
    );
}

#[test]
fn 切换键和初始模式可以配() {
    // 默认：Ctrl+空格，中文
    let settings = Config::parse("").unwrap().settings().unwrap();
    assert!(settings.toggle_keys.ctrl_space);
    assert!(!settings.toggle_keys.shift_tap);
    assert_eq!(settings.start_mode, Mode::Chinese);
    assert!(settings.indicator);

    // 两个都要
    let config = Config::parse("[engine]\ntoggle_keys = [\"ctrl+space\", \"shift\"]\n").unwrap();
    let settings = config.settings().unwrap();
    assert!(settings.toggle_keys.ctrl_space && settings.toggle_keys.shift_tap);

    // 空数组 = 不要切换键
    let config = Config::parse("[engine]\ntoggle_keys = []\n").unwrap();
    assert!(!config.settings().unwrap().toggle_keys.enabled());

    // 启动就是英文 + 不要提示
    let config = Config::parse("[engine]\nstart_mode = \"english\"\nindicator = false\n").unwrap();
    let settings = config.settings().unwrap();
    assert_eq!(settings.start_mode, Mode::English);
    assert!(!settings.indicator);
}

#[test]
fn 切换键写错了要报错() {
    let config = Config::parse("[engine]\ntoggle_keys = [\"ctrl+alt+del\"]\n").unwrap();
    let message = match config.settings() {
        Ok(_) => panic!("不认识的切换键该报错"),
        Err(e) => e.to_string(),
    };
    assert!(
        message.contains("ctrl+space"),
        "错误信息该说清能写什么：{message}"
    );

    // start_mode 只认 chinese / english
    assert!(Config::parse("[engine]\nstart_mode = \"zh\"\n").is_err());
}

#[test]
fn 能配五笔码表() {
    let config = Config::parse("[scheme]\nkind = \"table\"\nname = \"wubi\"\n").unwrap();
    match &config.scheme {
        SchemeConfig::Wubi { name, .. } => assert_eq!(name, "wubi"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn 波浪号会展开() {
    // 不改进程的 HOME：cargo test 是多线程跑的，改全局环境变量会跟
    // 「在线改配置_英文候选」那种顺带算默认路径的测试打架
    let home = Path::new("/home/tester");
    assert_eq!(expand_with_home("~/a/b", home), home.join("a/b"));
    assert_eq!(expand_with_home("/abs/path", home), Path::new("/abs/path"));
}

#[test]
fn 配置写错了要报错而不是默默用默认值() {
    // kind 拼错
    assert!(Config::parse("[scheme]\nkind = \"quanpin\"\n").is_err());
    // 双拼键位名字不认识（build_scheme 里会报错，这里先验预设表）
    let config =
        Config::parse("[scheme]\nkind = \"double-pinyin\"\nlayout = \"zi Ran Ma\"\n").unwrap();
    match &config.scheme {
        SchemeConfig::DoublePinyin { layout, .. } => assert!(Layout::preset(layout).is_none()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn 模板本身必须是合法配置() {
    let config = Config::parse(EXAMPLE).expect("仓库里那份示例配置要能解析");
    assert!(matches!(config.scheme, SchemeConfig::FullPinyin { .. }));
}

#[test]
fn 联想开关默认关且可配可写() {
    let mut config = Config::default();
    assert!(!config.engine.predict);
    assert!(!config.settings().unwrap().predict);

    let parsed = Config::parse("[engine]\npredict = true\n").unwrap();
    assert!(parsed.engine.predict);
    assert!(parsed.settings().unwrap().predict);

    config.set("engine.predict", "on").unwrap();
    assert!(config.engine.predict);

    let dir = std::env::temp_dir().join(format!("pliers-cfg-predict-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    write_setting(&path, "engine.predict", "true").unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("predict = true"), "{text}");
    assert!(Config::parse(&text).unwrap().engine.predict);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 候选框主题默认跟随系统浅色且支持切换和写回() {
    let mut config = Config::default();
    assert_eq!(config.popup.theme, "auto");
    assert_eq!(config.resolve_skin().unwrap().name, "light");
    assert_eq!(
        config
            .resolve_skin_for(SystemColorScheme::Light)
            .unwrap()
            .name,
        "light"
    );
    assert_eq!(
        config
            .resolve_skin_for(SystemColorScheme::Dark)
            .unwrap()
            .name,
        "dark"
    );

    config.set("popup.theme", "nord").unwrap();
    assert_eq!(config.popup.theme, "nord");

    config.set("popup.theme", "Tokyo-Night").unwrap();
    assert_eq!(config.popup.theme, "tokyo-night");

    config.set("popup.theme", "system").unwrap();
    assert_eq!(config.popup.theme, "auto");

    assert!(config.set("popup.theme", "unknown-theme").is_err());
    assert_eq!(config.popup.theme, "auto", "报错了就不该改动");

    let parsed = Config::parse("[popup]\ntheme = \"catppuccin-mocha\"\n").unwrap();
    assert_eq!(parsed.popup.theme, "catppuccin-mocha");

    let dir = std::env::temp_dir().join(format!("pliers-theme-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("config.toml");
    write_setting(&path, "popup.theme", "gruvbox-dark").unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(Config::parse(&text).unwrap().popup.theme, "gruvbox-dark");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 自定义内联方案免词库运行且支持满码自动上屏() {
    let dir = std::env::temp_dir().join(format!("pliers-custom-ime-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let scheme_file = dir.join("sym.toml");
    std::fs::write(
        &scheme_file,
        r#"
name = "sym"
label = "快捷符号"
kind = "table"
max_code_len = 2
auto_commit = true

[entries]
ok = ["✓"]
no = ["✗"]
"#,
    )
    .unwrap();

    let mut config = Config::default();
    config.dict.user_path = dir.join("user.db").display().to_string();
    config.scheme = SchemeConfig::Custom {
        name: scheme_file.display().to_string(),
    };
    let mut engine = crate::Engine::from_config(&config).unwrap();
    assert_eq!(engine.scheme_label(), "快捷符号");

    let press = |ch: char| crate::KeyInput {
        keycode: ch as u32,
        ..crate::KeyInput::press(crate::Key::Char(ch))
    };
    let first = engine.on_key(press('o'));
    assert!(matches!(first, crate::Action::UpdatePreedit(ref p) if p.candidates == ["✓"]));
    // 第 2 码达到 max_code_len 且候选唯一，应自动上屏「✓」
    let second = engine.on_key(press('k'));
    assert_eq!(second, crate::Action::Commit("✓".to_string()));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 候选框字体支持切换与_auto_恢复默认() {
    let mut config = Config::default();
    assert_eq!(config.popup.font, None);

    config.set("popup.font", "Noto Serif CJK SC").unwrap();
    assert_eq!(config.popup.font.as_deref(), Some("Noto Serif CJK SC"));

    // `auto` 或空串均可恢复自动字体选择
    config.set("popup.font", "auto").unwrap();
    assert_eq!(config.popup.font, None);

    config.set("popup.font", "LXGW WenKai").unwrap();
    config.set("popup.font", "").unwrap();
    assert_eq!(config.popup.font, None);

    let dir = std::env::temp_dir().join(format!("pliers-font-cfg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    write_setting(&path, "popup.font", "Noto Serif CJK SC").unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        Config::parse(&text).unwrap().popup.font.as_deref(),
        Some("Noto Serif CJK SC")
    );
    write_setting(&path, "popup.font", "auto").unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        Config::parse(&text).unwrap().resolve_skin().unwrap().font,
        None
    );
    let _ = std::fs::remove_dir_all(&dir);
}
