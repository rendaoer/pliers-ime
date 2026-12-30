use super::*;

#[test]

fn 输入时间日期星期和中英文关键词在次位输出动态时间() {
    let dict = dict::testing::sample_dict_with(&[
        ("ri qi", "日期", 500_000),
        ("jin tian", "今天", 600_000),
        ("xing qi", "星期", 400_000),
    ]);
    let scheme = FullPinyin::new(dict.syllables(), true);
    let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());

    // 1) 全拼「时间」：第 1 位仍是「时间」，第 2 位是 HH:MM:SS，第 3 位是 YYYY-MM-DD HH:MM:SS
    type_letters(&mut engine, "shijian");
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "时间", "{cands:?}");
    assert_eq!(cands[1].len(), 8, "次位应为 HH:MM:SS：{cands:?}");
    assert_eq!(&cands[1][2..3], ":");
    assert_eq!(&cands[1][5..6], ":");
    assert_eq!(
        cands[2].len(),
        19,
        "第 3 位应为 YYYY-MM-DD HH:MM:SS：{cands:?}"
    );
    // 选中次位时间上屏不应写入 user_word
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('2'))),
        Action::Commit(cands[1].clone())
    );
    assert!(
        engine
            .dict
            .boosts(std::slice::from_ref(&cands[1]))
            .is_empty()
    );

    // 2) 全拼「日期」：第 1 位「日期」，第 2 位 YYYY-MM-DD，第 3 位 YYYY年MM月DD日
    type_letters(&mut engine, "riqi");
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "日期", "{cands:?}");
    assert_eq!(cands[1].len(), 10, "次位应为 YYYY-MM-DD：{cands:?}");
    assert!(cands[2].contains('年') && cands[2].contains('月') && cands[2].contains('日'));
    engine.on_key(key(KEY_ESCAPE));

    // 3) 英文 `time` 与首字母大写 `Time`：第 1 位保持英文原词，次位输出 HH:MM:SS
    type_letters(&mut engine, "time");
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "time", "{cands:?}");
    assert_eq!(cands[1].len(), 8, "打 time 次位应为 HH:MM:SS：{cands:?}");
    engine.on_key(key(KEY_ESCAPE));

    // 组词中混入大小写（如 `tIme`）走 literal_candidates 时同样在次位输出动态时间
    for ch in "tIme".chars() {
        engine.on_key(KeyInput::press(Key::Char(ch)));
    }
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "tIme", "{cands:?}");
    assert_eq!(cands[1].len(), 8, "打 tIme 次位应为 HH:MM:SS：{cands:?}");
    engine.on_key(key(KEY_ESCAPE));

    // 4) 星期：第 1 位「星期」，次位「星期X」/「周X」
    type_letters(&mut engine, "xingqi");
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "星期", "{cands:?}");
    assert!(cands[1].starts_with("星期"), "{cands:?}");
    assert!(cands[2].starts_with('周'), "{cands:?}");
}

#[test]
fn 以词定字支持左右中括号取首尾字并避开翻页和单字() {
    let mut engine = engine();
    // `nihao` 首位是「你好」：按 `[` 取首字「你」
    type_letters(&mut engine, "nihao");
    assert_eq!(engine.preedit().candidates[0], "你好");
    assert_eq!(engine.on_key(key(b'[' as u32)), Action::Commit("你".into()));
    assert_eq!(engine.text(), "");
    // 被吃掉的 `[` 抬起也应吃掉
    assert_eq!(
        engine.on_key(KeyInput {
            pressed: false,
            ..key(b'[' as u32)
        }),
        Action::Swallow
    );

    // 按 `]` 取尾字「好」
    type_letters(&mut engine, "nihao");
    assert_eq!(engine.on_key(key(b']' as u32)), Action::Commit("好".into()));

    // 单字候选（如 `ni` → 「你」）按 `[` 回退为正常中文标点「【」
    type_letters(&mut engine, "ni");
    assert_eq!(engine.preedit().candidates[0], "你");
    assert_eq!(
        engine.on_key(key(b'[' as u32)),
        Action::Commit("你【".into())
    );

    // 英文候选（`hello`）按 `[` 不做以词定字，回退正常标点
    type_letters(&mut engine, "hello");
    assert_eq!(
        engine.on_key(key(b'[' as u32)),
        Action::Commit("hello【".into())
    );

    // 关闭 bracket_pick 后，`nihao` + `[` 直接输出「你好【」
    let mut off = engine_with(Settings {
        bracket_pick: false,
        ..Settings::default()
    });
    type_letters(&mut off, "nihao");
    assert_eq!(
        off.on_key(key(b'[' as u32)),
        Action::Commit("你好【".into())
    );

    // 若显式启用 `[`/`]` 翻页，翻页优先于以词定字
    let mut paged = engine_with(Settings {
        page_keys: PageKeys::parse(&["bracket".into()]).unwrap(),
        ..Settings::default()
    });
    type_letters(&mut paged, "nihao");
    assert!(matches!(
        paged.on_key(key(b']' as u32)),
        Action::UpdatePreedit(_)
    ));
}

#[test]
fn 自定义短语与内置动态模板uuid和iso() {
    let mut engine = engine_with(Settings {
        snippets: snippets::Snippets::from_pairs([
            ("shrug", vec!["¯\\_(ツ)_/¯"]),
            ("mail", vec!["dao@example.com"]),
            ("你好", vec!["Hello, Pliers!"]),
            ("todo", vec!["TODO({date}): "]),
        ]),
        ..Settings::default()
    });

    // 1) 无常规词库命中的自定义短语直接排第 1 位，空格即上屏
    type_letters(&mut engine, "shrug");
    assert_eq!(engine.preedit().candidates[0], "¯\\_(ツ)_/¯");
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("¯\\_(ツ)_/¯".into())
    );

    // 2) 命中常规英文词（`mail`）时，短语排次位，不抢占第 1 位
    type_letters(&mut engine, "mail");
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "mail", "{cands:?}");
    assert_eq!(cands[1], "dao@example.com", "{cands:?}");
    engine.on_key(key(KEY_ESCAPE));

    // 3) 命中首位中文词（`nihao` → 「你好」）时，中文键短语排次位
    type_letters(&mut engine, "nihao");
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "你好", "{cands:?}");
    assert_eq!(cands[1], "Hello, Pliers!", "{cands:?}");
    engine.on_key(key(KEY_ESCAPE));

    // 4) 模板占位符 `{date}` 自动展开
    type_letters(&mut engine, "todo");
    let todo_hit = engine
        .preedit()
        .candidates
        .iter()
        .find(|c| c.starts_with("TODO("))
        .cloned()
        .expect("应包含展开后的 TODO({date}) 短语");
    assert_eq!(todo_hit.len(), "TODO(2026-12-26): ".len(), "{todo_hit}");
    engine.on_key(key(KEY_ESCAPE));

    // 5) 内置 `uuid` 与 `iso` 动态模板在次位输出
    type_letters(&mut engine, "uuid");
    let cands = engine.preedit().candidates.clone();
    assert!(cands[0].eq_ignore_ascii_case("uuid"), "{cands:?}");
    assert_eq!(cands[1].len(), 36, "次位应为 UUID v4：{cands:?}");
    engine.on_key(key(KEY_ESCAPE));

    type_letters(&mut engine, "iso");
    let cands = engine.preedit().candidates.clone();
    assert!(
        cands.iter().any(|c| c.contains('T') && c.len() == 25),
        "应包含 ISO 8601 时间：{cands:?}"
    );
}

#[test]
fn 中英文自动加空格_盘古之白() {
    let mut engine = engine_with(Settings {
        auto_space: true,
        ..Settings::default()
    });

    // 中文 → 英文：自动补空格
    type_letters(&mut engine, "nihao");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好".into()));
    type_letters(&mut engine, "hello");
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit(" hello".into())
    );
    // 英文 → 中文：自动补空格
    type_letters(&mut engine, "nihao");
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit(" 你好".into())
    );
    // 中文 → 数字转发：自动补空格再转发数字，之后数字 → 中文再补空格
    assert_eq!(
        engine.on_key(key(b'2' as u32)),
        Action::CommitAndForward(" ".into())
    );
    type_letters(&mut engine, "nihao");
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit(" 你好".into())
    );
    // 中文标点后接英文：绝不加空格
    assert_eq!(engine.on_key(key(b',' as u32)), Action::Commit("，".into()));
    type_letters(&mut engine, "hello");
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("hello".into())
    );
    // 手动敲空格后接中文：绝不加双空格
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Forward);
    type_letters(&mut engine, "nihao");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好".into()));
    // 退格/回车清空上下文后不误补空格
    assert_eq!(engine.on_key(key(KEY_BACKSPACE)), Action::Forward);
    type_letters(&mut engine, "hello");
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("hello".into())
    );
}

#[test]
fn 内联快捷计算器与中文金额大写() {
    let mut engine = engine();
    // 输入 `=128*36`：第 1 位为 4608，同时给出等式、金融大写、中文小写
    for ch in "=128*36".chars() {
        engine.on_key(key(ch as u32));
    }
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "4608", "{cands:?}");
    assert_eq!(cands[1], "128*36=4608", "{cands:?}");
    assert_eq!(cands[2], "肆仟陆佰零捌元整", "{cands:?}");
    assert_eq!(cands[3], "四千六百零八", "{cands:?}");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("4608".into()));

    // 带括号和小数：`=(199+299)*0.8` → `398.4`，不被中文标点拦截括号
    for ch in "=(199+299)*0.8".chars() {
        engine.on_key(key(ch as u32));
    }
    assert_eq!(engine.preedit().candidates[0], "398.4");
    // 切到金额大写上屏（单页内用 Tab 切换）
    engine.on_key(key(KEY_TAB));
    engine.on_key(key(KEY_TAB));
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("叁佰玖拾捌元肆角整".into())
    );

    // 只敲一个 `=` 再按空格直接输出 `=`，不干扰正常输入
    engine.on_key(key(b'=' as u32));
    assert_eq!(engine.preedit().candidates, ["="]);
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("=".into()));

    // 关闭开关后 `=` 原样转发
    let mut off = engine_with(Settings {
        calculator: false,
        ..Settings::default()
    });
    assert_eq!(off.on_key(key(b'=' as u32)), Action::Forward);
}

#[test]
fn 快捷特殊符号面板与路径原文兼容() {
    let mut engine = engine();
    // 1) `/jt` 触发箭头符号，按 `1` 直接上屏 `→`
    for ch in "/jt".chars() {
        engine.on_key(key(ch as u32));
    }
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "→", "{cands:?}");
    assert_eq!(cands[1], "←", "{cands:?}");
    assert_eq!(engine.on_key(key(b'2' as u32)), Action::Commit("←".into()));

    // 2) `/math` 触发数学符号
    for ch in "/math".chars() {
        engine.on_key(key(ch as u32));
    }
    assert_eq!(engine.preedit().candidates[0], "≠");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("≠".into()));

    // 3) 单独打 `/` 再按空格直接输出 `/`
    engine.on_key(key(b'/' as u32));
    assert_eq!(engine.preedit().candidates[0], "/");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("/".into()));

    // 4) 打路径 `/etc/nixos/v2.nix` 自动转为路径原文，数字不触发选词，空格整串上屏
    for ch in "/etc/nixos/v2.nix".chars() {
        engine.on_key(key(ch as u32));
    }
    assert_eq!(engine.preedit().candidates, ["/etc/nixos/v2.nix"]);
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("/etc/nixos/v2.nix".into())
    );

    // 5) 关闭开关后 `/` 原样转发
    let mut off = engine_with(Settings {
        quick_symbol: false,
        ..Settings::default()
    });
    assert_eq!(off.on_key(key(b'/' as u32)), Action::Forward);
}

#[test]
fn 斜杠面板支持分类下钻_模糊直达_动态命令与斜杠单词补全学习() {
    let mut engine = engine();

    // 1) 单打 `/`：第 1 位是 `/`，后面含高频符号与可下钻分类（如 `表情 /bq`），选中下钻不直接上屏标签
    engine.on_key(key(b'/' as u32));
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "/", "{cands:?}");
    let bq_idx = cands
        .iter()
        .position(|c| c == "表情 /bq")
        .expect("单打 / 应包含下钻分类 表情 /bq");
    // 按对应数字键（1-based）下钻到 `/bq`
    let digit = (b'1' + bq_idx as u8) as u32;
    let action = engine.on_key(key(digit));
    assert!(
        matches!(action, Action::UpdatePreedit(_)),
        "选中分类入口应下钻刷新候选而非上屏：{action:?}"
    );
    assert_eq!(engine.text(), "/bq");
    assert_eq!(engine.preedit().candidates[0], "😀");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("😀".into()));

    // 2) 打 `//`：第 1 位保持 `//`（不干扰注释），紧接分类目录
    engine.on_key(key(b'/' as u32));
    engine.on_key(key(b'/' as u32));
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "//", "{cands:?}");
    assert_eq!(cands[1], "表情 /bq", "{cands:?}");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("//".into()));

    // 3) 模糊纠错与单符号直达：`/emjoi`、`/pi`
    for ch in "/emjoi".chars() {
        engine.on_key(key(ch as u32));
    }
    assert_eq!(engine.preedit().candidates[0], "表情 /bq");
    assert!(engine.preedit().candidates.contains(&"😀".to_string()));
    engine.on_key(key(KEY_ESCAPE));

    for ch in "/pi".chars() {
        engine.on_key(key(ch as u32));
    }
    assert_eq!(engine.preedit().candidates[0], "π");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("π".into()));

    // 4) `/` 动态命令：`/time`、`/date`、`/uuid`
    for ch in "/time".chars() {
        engine.on_key(key(ch as u32));
    }
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0].len(), 8, "/time 首位应为 HH:MM:SS：{cands:?}");
    assert_eq!(&cands[0][2..3], ":");
    engine.on_key(key(KEY_ESCAPE));

    for ch in "/uuid".chars() {
        engine.on_key(key(ch as u32));
    }
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0].len(), 36, "/uuid 首位应为 UUID v4：{cands:?}");
    engine.on_key(key(KEY_ESCAPE));

    // 5) `/单词` Agent 命令补全 + 英文词表补全 + 使用频次学习
    for ch in "/gr".chars() {
        engine.on_key(key(ch as u32));
    }
    assert!(
        engine
            .preedit()
            .candidates
            .contains(&"/grill-me".to_string()),
        "{:?}",
        engine.preedit().candidates
    );
    engine.on_key(key(KEY_ESCAPE));

    // 输入 `/com` 包含 `/compact` 和 `/commit`；手动选中 `/commit` 后下次 `/com` 首位变成 `/commit`
    for ch in "/com".chars() {
        engine.on_key(key(ch as u32));
    }
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "/compact", "{cands:?}");
    let commit_idx = cands
        .iter()
        .position(|c| c == "/commit")
        .expect("/com 应包含 /commit");
    assert_eq!(
        engine.on_key(key((b'1' + commit_idx as u8) as u32)),
        Action::Commit("/commit".into())
    );
    // 再次输入 `/com`，刚选过的 `/commit` 应自动升到第 1 位
    for ch in "/com".chars() {
        engine.on_key(key(ch as u32));
    }
    assert_eq!(
        engine.preedit().candidates[0],
        "/commit",
        "刚选过的 /commit 应按频率升到首位：{:?}",
        engine.preedit().candidates
    );
    // 并且不会把 `/commit` 记作中文 prev_word 污染后续选词
    assert!(engine.prev_word.is_none());
    engine.on_key(key(KEY_ESCAPE));
}

#[test]
fn 离线简繁切换支持候选和上屏转繁体且共享简体用户词频() {
    let mut engine = engine_with(Settings {
        traditional: true,
        ..Settings::default()
    });

    // `shijie` 在测试词库里为「世界」，`nihaoma` 为「你好吗」→ 繁体「你好嗎」
    type_letters(&mut engine, "nihaoma");
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands[0], "你好嗎", "繁体模式候选框应显示繁体：{cands:?}");
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("你好嗎".into())
    );

    // 计算器中文金额大写也同步转繁体（陆 → 陸）
    for ch in "=4608".chars() {
        engine.on_key(key(ch as u32));
    }
    assert!(
        engine
            .preedit()
            .candidates
            .contains(&"肆仟陸佰零捌元整".to_string()),
        "{:?}",
        engine.preedit().candidates
    );
    engine.on_key(key(KEY_ESCAPE));

    // 切回简体后恢复简体输出
    engine.set_traditional(false);
    type_letters(&mut engine, "nihaoma");
    assert_eq!(engine.preedit().candidates[0], "你好吗");
}

#[test]
fn 首字母大写自动进英文补全与长句多档分段确认() {
    // 1) 开启 capital_english 后，中文模式下直接敲 `Hel` / `Nix` 不再分裂成 `H饿了`
    let mut cap = engine_with(Settings {
        capital_english: true,
        ..Settings::default()
    });
    for ch in "Hel".chars() {
        cap.on_key(key(ch as u32));
    }
    let cands = cap.preedit().candidates.clone();
    assert_eq!(cands[0], "Hel", "{cands:?}");
    assert!(cands.contains(&"Hello".to_string()), "{cands:?}");
    assert!(cands.contains(&"Help".to_string()), "{cands:?}");
    assert_eq!(cap.on_key(key(KEY_SPACE)), Action::Commit("Hel".into()));

    for ch in "Nixo".chars() {
        cap.on_key(key(ch as u32));
    }
    let nix_cands = cap.preedit().candidates.clone();
    assert_eq!(nix_cands[0], "Nixo", "{nix_cands:?}");
    assert!(nix_cands.contains(&"NixOS".to_string()), "{nix_cands:?}");
    cap.on_key(key(KEY_ESCAPE));

    // 2) 长句（超过 6 个音节）也能稳定找出前部 2 字词逐词分段确认
    let mut long_eng = engine();
    type_letters(&mut long_eng, "nihaobunengnihaoma");
    let long_cands = long_eng.preedit().candidates.clone();
    assert!(
        long_cands.contains(&"你好".to_string()),
        "超长句应能找出开头两字词「你好」用于逐词分段确认：{long_cands:?}"
    );
    let Action::CommitAndContinue(first, rest) = pick(&mut long_eng, "你好") else {
        panic!("选前缀词应触发分段上屏");
    };
    assert_eq!(first, "你好");
    assert_eq!(rest.text, "bunengnihaoma");
}

#[test]
fn 翻页与选词按键支持按配置切换() {
    // 1) 将 left_right 设为 candidate：←/→ 改为逐个切换候选
    let mut lr_cand = engine_with(Settings {
        left_right: LeftRightMode::Candidate,
        ..Settings::default()
    });
    type_letters(&mut lr_cand, "ni");
    let second = lr_cand.preedit().candidates[1].clone();
    lr_cand.on_key(key(KEY_RIGHT));
    assert_eq!(lr_cand.preedit().selected, 1);
    assert_eq!(lr_cand.on_key(key(KEY_SPACE)), Action::Commit(second));

    // 2) 从 page_keys 去掉 arrows 与 tab：↑/↓ 与 Tab/Shift+Tab 自动变为逐个切换候选，PgUp/PgDn 翻页
    let mut vertical_nav = engine_with(Settings {
        page_keys: PageKeys::parse(&["page".into()]).unwrap(),
        ..Settings::default()
    });
    type_letters(&mut vertical_nav, "ni");
    assert_eq!(vertical_nav.preedit().pages, 3);
    vertical_nav.on_key(key(KEY_DOWN));
    assert_eq!(
        (vertical_nav.preedit().page, vertical_nav.preedit().selected),
        (0, 1)
    );
    vertical_nav.on_key(key(KEY_TAB));
    assert_eq!(
        (vertical_nav.preedit().page, vertical_nav.preedit().selected),
        (0, 2)
    );
    vertical_nav.on_key(key(KEY_UP));
    assert_eq!(
        (vertical_nav.preedit().page, vertical_nav.preedit().selected),
        (0, 1)
    );
    vertical_nav.on_key(key(KEY_PAGE_DOWN));
    assert_eq!(
        (vertical_nav.preedit().page, vertical_nav.preedit().selected),
        (1, 0)
    );
}

#[test]
fn 分号与单引号快选第2和第3候选且非组词态仍输出中文标点() {
    let dict = crate::dict::testing::sample_dict();
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), dict.syllables(), true);
    let mut engine = Engine::new(
        dict,
        Box::new(flypy),
        Settings {
            quick_pick: true,
            ..Settings::default()
        },
    );

    // 1) 组词中按 `;` 直接上屏第 2 候选（`ni` → 第 2 个是「尼」）
    type_letters(&mut engine, "ni");
    let second = engine.preedit().candidates[1].clone();
    assert_eq!(engine.on_key(key(b';' as u32)), Action::Commit(second));

    // 2) 组词中按 `'` 直接上屏第 3 候选（`ni` → 第 3 个是「泥」）
    type_letters(&mut engine, "ni");
    let third = engine.preedit().candidates[2].clone();
    assert_eq!(engine.on_key(key(b'\'' as u32)), Action::Commit(third));

    // 3) 非组词态按 `;` 与 `'` 照常输出中文标点 `；` 与成对单引号
    assert_eq!(
        engine.on_key(key(b';' as u32)),
        Action::Commit("；".to_string())
    );
    assert_eq!(
        engine.on_key(key(b'\'' as u32)),
        Action::Commit("‘".to_string())
    );
    assert_eq!(
        engine.on_key(key(b'\'' as u32)),
        Action::Commit("’".to_string())
    );
}

#[test]
fn 反引号辅助码精准过滤单字重码并干净上屏() {
    let dict = crate::dict::testing::sample_dict();
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), dict.syllables(), true);
    let mut engine = Engine::new(
        dict,
        Box::new(flypy),
        Settings {
            aux_code: true,
            aux_table: crate::aux::AuxTable::load(None),
            ..Settings::default()
        },
    );

    // `ni` 正常第 1 是「你」，按 `` `d ``（三点水）后应过滤出「泥」置顶
    type_letters(&mut engine, "ni");
    assert_eq!(engine.preedit().candidates[0], "你");
    engine.on_key(key(b'`' as u32));
    engine.on_key(key(b'd' as u32));
    assert_eq!(
        engine.preedit().candidates[0],
        "泥",
        "ni`d 应筛出「泥」：{:?}",
        engine.preedit().candidates
    );
    // 空格上屏应把整串 `ni`d` 一起吃掉，不残留缓冲
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("泥".to_string())
    );
    assert_eq!(engine.text(), "");

    // 光标在开头（edit_cursor == 0）敲反引号不会生成空主码 `` `ni ``
    type_letters(&mut engine, "ni");
    engine.on_key(key(KEY_HOME));
    let _ = engine.on_key(key(b'`' as u32));
    assert!(!engine.text().starts_with('`'));

    // 光标移回反引号左侧后，应可正常编辑主编码（不被 aux_split 阻断）
    type_letters(&mut engine, "n");
    engine.on_key(key(b'`' as u32));
    engine.on_key(key(b'd' as u32));
    assert_eq!(engine.text(), "n`d");
    // 光标左移 2 格到 `n` 后、`` ` `` 前，补上 `i` 形成 `ni`d`
    engine.on_key(key(KEY_LEFT));
    engine.on_key(key(KEY_LEFT));
    engine.on_key(key(b'i' as u32));
    assert_eq!(engine.text(), "ni`d");
    assert_eq!(engine.preedit().candidates[0], "泥");
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("泥".to_string())
    );
}

#[test]
fn 同时按左右_shift_不误触发轻按切换() {
    let mut eng = engine_with(Settings {
        toggle_keys: ToggleKeys::parse(&["shift".into()]).unwrap(),
        ..Settings::default()
    });
    assert_eq!(eng.mode(), Mode::Chinese);
    eng.on_key(KeyInput::press(Key::ShiftLeft));
    eng.on_key(KeyInput::press(Key::ShiftRight));
    eng.on_key(KeyInput {
        pressed: false,
        ..KeyInput::press(Key::ShiftRight)
    });
    eng.on_key(KeyInput {
        pressed: false,
        ..KeyInput::press(Key::ShiftLeft)
    });
    assert_eq!(eng.mode(), Mode::Chinese, "同时按两侧 Shift 不应误切中英文");
}
