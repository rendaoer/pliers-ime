use super::*;

#[test]

fn 没在组词时没有候选() {
    let mut engine = engine();
    assert!(engine.preedit().candidates.is_empty());
    type_letters(&mut engine, "n");
    engine.on_key(key(KEY_BACKSPACE));
    assert!(engine.preedit().candidates.is_empty());
}

#[test]
fn 左右键移动编码光标并支持中间插入与删除() {
    let mut engine = engine();
    // 打错成 `nhao`，用 ← 移回第 1 个字符后插入 `i` → 变成 `nihao` → 「你好」
    type_letters(&mut engine, "nhao");
    assert_eq!(engine.preedit().cursor_byte, 4);
    engine.on_key(key(KEY_LEFT));
    engine.on_key(key(KEY_LEFT));
    engine.on_key(key(KEY_LEFT));
    assert_eq!(engine.preedit().cursor_byte, 1);
    engine.on_key(key(b'i' as u32));
    assert_eq!(engine.text(), "nihao");
    assert_eq!(engine.preedit().cursor_byte, 2);
    assert_eq!(engine.preedit().candidates[0], "你好");

    // Home / End 跳转开头和末尾，→ 右移，中间 Backspace 删左字、Del 删右字
    engine.on_key(key(KEY_HOME));
    assert_eq!(engine.preedit().cursor_byte, 0);
    // → 右移一格到 `n` 之后，按 Backspace 删掉 `n`
    engine.on_key(key(KEY_RIGHT));
    assert_eq!(engine.preedit().cursor_byte, 1);
    engine.on_key(key(KEY_BACKSPACE));
    assert_eq!(engine.text(), "ihao");
    assert_eq!(engine.preedit().cursor_byte, 0);
    // 插回 `n`，再按 Del 删掉紧随其后的 `i`，再插回 `i`
    engine.on_key(key(b'n' as u32));
    engine.on_key(key(KEY_DELETE));
    assert_eq!(engine.text(), "nhao");
    engine.on_key(key(b'i' as u32));
    assert_eq!(engine.text(), "nihao");
    engine.on_key(key(KEY_END));
    assert_eq!(engine.preedit().cursor_byte, 5);
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好".into()));
}

#[test]
fn 上下键整页翻() {
    let mut engine = engine();
    type_letters(&mut engine, "ni");
    // 候选框是横排的：上下 = 换一行 = 整页翻，页内位置保持
    assert_eq!(engine.preedit().candidates.len(), 7, "一页 7 个");
    engine.on_key(key(KEY_DOWN));
    let preedit = engine.preedit();
    assert_eq!(preedit.page, 1, "↓ 直接到第 2 页");
    assert_eq!(preedit.selected, 0, "页内位置保持");
    engine.on_key(key(KEY_DOWN));
    assert_eq!(
        engine.preedit().page,
        2,
        "再 ↓ 到第 3 页（最后一页剩 6 个）"
    );
    engine.on_key(key(KEY_DOWN));
    assert_eq!(engine.preedit().page, 0, "翻到头绕回第 1 页");
    engine.on_key(key(KEY_UP));
    assert_eq!(engine.preedit().page, 2, "↑ 往回一页");
}

#[test]
fn tab_默认逐个选候选_配置后可整页翻页() {
    // 默认：Tab / Shift+Tab 逐个选择下一个/上一个候选（绕圈，跨页自动翻页）
    let mut engine = engine();
    type_letters(&mut engine, "ni");
    assert_eq!(engine.preedit().pages, 3);
    engine.on_key(key(KEY_TAB));
    assert_eq!((engine.preedit().page, engine.preedit().selected), (0, 1));
    engine.on_key(key(KEY_TAB));
    assert_eq!((engine.preedit().page, engine.preedit().selected), (0, 2));
    engine.on_key(key(KEY_ISO_LEFT_TAB));
    assert_eq!((engine.preedit().page, engine.preedit().selected), (0, 1));
    let second = engine.preedit().candidates[1].clone();
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit(second));

    // 显式在 page_keys 加入 `tab` 后，Tab / Shift+Tab 变为整页翻页
    let mut paged = engine_with(Settings {
        page_keys: PageKeys::parse(&["arrows".into(), "page".into(), "tab".into()]).unwrap(),
        ..Settings::default()
    });
    type_letters(&mut paged, "ni");
    paged.on_key(key(KEY_TAB));
    assert_eq!((paged.preedit().page, paged.preedit().selected), (1, 0));
    paged.on_key(key(KEY_TAB));
    assert_eq!((paged.preedit().page, paged.preedit().selected), (2, 0));
    paged.on_key(key(KEY_ISO_LEFT_TAB));
    assert_eq!((paged.preedit().page, paged.preedit().selected), (1, 0));
}

#[test]
fn 候选多了会分页() {
    let mut engine = engine();
    type_letters(&mut engine, "ni");
    let preedit = engine.preedit();
    assert_eq!(preedit.candidates.len(), 7, "一页 7 个");
    assert_eq!(preedit.page, 0);
    assert_eq!(preedit.pages, 3, "词库里 ni 有 20 个候选 → 3 页");
}

#[test]
fn 单页内_tab_切换候选且绕圈() {
    let mut engine = engine();
    type_letters(&mut engine, "hel");
    assert_eq!(engine.preedit().pages, 1);
    let second = engine.preedit().candidates[1].clone();
    engine.on_key(key(KEY_TAB));
    assert_eq!(engine.preedit().selected, 1);
    engine.on_key(key(KEY_ISO_LEFT_TAB));
    assert_eq!(engine.preedit().selected, 0);
    engine.on_key(key(KEY_ISO_LEFT_TAB));
    assert_eq!(
        engine.preedit().selected,
        engine.preedit().candidates.len() - 1
    );
    engine.on_key(key(KEY_TAB));
    engine.on_key(key(KEY_TAB));
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit(second));
}

#[test]
fn 翻页键默认只用方向键和_page_并支持自定义配置() {
    // 默认只启用 ↑/↓ 和 PageUp/PageDown，不占用 `-` `=` 和 `,` `.`
    let mut default_engine = engine();
    type_letters(&mut default_engine, "ni");
    for (pressed, want_page) in [
        (KEY_PAGE_DOWN, 1),
        (KEY_PAGE_UP, 0),
        (KEY_DOWN, 1),
        (KEY_UP, 0),
    ] {
        default_engine.on_key(key(pressed));
        assert_eq!(default_engine.preedit().page, want_page);
    }
    // 默认下 `-` 不翻页（交给正常符号逻辑）
    let first = default_engine.preedit().candidates[0].clone();
    assert_eq!(
        default_engine.on_key(key(KEY_MINUS)),
        Action::CommitAndForward(first)
    );

    // 显式开启全部翻页键（含 -/=、[ / ]、,/.）后全部可用
    let mut custom = engine_with(Settings {
        chinese_punctuation: false,
        page_keys: PageKeys::parse(&[
            "arrows".into(),
            "page".into(),
            "minus_equal".into(),
            "bracket".into(),
            "comma_period".into(),
        ])
        .unwrap(),
        ..Settings::default()
    });
    type_letters(&mut custom, "ni");
    let first = custom.preedit().candidates[0].clone();
    assert!(matches!(
        custom.on_key(key(KEY_PERIOD)),
        Action::UpdatePreedit(_)
    ));
    assert_eq!(custom.preedit().page, 1);
    assert_ne!(custom.preedit().candidates[0], first);
    custom.on_key(key(KEY_COMMA));
    assert_eq!(custom.preedit().page, 0);

    for (pressed, want_page) in [
        (KEY_EQUAL, 1),
        (KEY_MINUS, 0),
        (b']' as u32, 1),
        (b'[' as u32, 0),
        (KEY_PAGE_DOWN, 1),
        (KEY_PAGE_UP, 0),
        (KEY_PERIOD, 1),
        (KEY_COMMA, 0),
        (KEY_DOWN, 1),
        (KEY_UP, 0),
    ] {
        custom.on_key(key(pressed));
        assert_eq!(
            custom.preedit().page,
            want_page,
            "按 {} 之后该在第 {} 页",
            pressed,
            want_page
        );
    }
}

#[test]
fn 英文和代码串中的连接符并入原文留在选词框() {
    // 默认释放 `-` `=` 且智能识别非拼音英文/代码串：连字符/下划线/点/斜杠不自动上屏中文
    for sample in [
        "pliers-ime",
        "foo_bar",
        "config.toml",
        "src/main.rs",
        "user@example.com",
    ] {
        let mut engine = engine();
        for ch in sample.chars() {
            let action = engine.on_key(KeyInput::press(Key::Char(ch)));
            assert!(
                matches!(action, Action::UpdatePreedit(_)),
                "输入 {sample:?} 的 {ch:?} 不该提前上屏，实际 {action:?}"
            );
        }
        assert_eq!(engine.text(), sample);
        assert_eq!(engine.preedit().candidates, [sample]);
        assert_eq!(
            engine.on_key(KeyInput::press(Key::SPACE)),
            Action::Commit(sample.into())
        );
    }

    // 中文拼音后打中文句读标点依然流畅连打上屏
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char(','))),
        Action::Commit("你好，".into())
    );
}

#[test]
fn 高频整句压过冷门词库词且选整句能公平调频() {
    // 复现真实词库 `uima`（shi ma）场景：词库里只有权重极低的「事妈」(52)，
    // 而「是」(800万) + 「吗」(100万) 拼出的整句「是吗」应天然排在前面；
    // 且即便用户曾误选过冷门词，连续选择整句候选后「是吗」也能公平翻回第一。
    let dict = dict::testing::sample_dict_with(&[("shi ma", "事妈", 52)]);
    let scheme = DoublePinyin::new(Layout::preset("flypy").unwrap(), dict.syllables(), true);
    let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());

    // 1) 冷启动：「是吗」直接排在「事妈」前面
    type_letters(&mut engine, "uima");
    let cands = engine.preedit().candidates;
    assert_eq!(
        cands[0], "是吗",
        "高频自然整句应压过权重 52 的冷门词：{cands:?}"
    );
    assert!(cands.contains(&"事妈".to_string()), "{cands:?}");

    // 2) 模拟误选了 2 次「事妈」，它会暂时顶到第一
    let idx_shma = cands.iter().position(|c| c == "事妈").unwrap();
    engine.on_key(KeyInput::press(Key::Char((b'1' + idx_shma as u8) as char)));
    type_letters(&mut engine, "uima");
    let idx_shma = engine
        .preedit()
        .candidates
        .iter()
        .position(|c| c == "事妈")
        .unwrap();
    engine.on_key(KeyInput::press(Key::Char((b'1' + idx_shma as u8) as char)));

    type_letters(&mut engine, "uima");
    assert_eq!(engine.preedit().candidates[0], "事妈");

    // 3) 连续选 2 次「是吗」后，「是吗」凭 user_word + 等效权重重新稳压「事妈」
    for _ in 0..2 {
        let idx = engine
            .preedit()
            .candidates
            .iter()
            .position(|c| c == "是吗")
            .unwrap();
        engine.on_key(KeyInput::press(Key::Char((b'1' + idx as u8) as char)));
        type_letters(&mut engine, "uima");
    }
    assert_eq!(
        engine.preedit().candidates[0],
        "是吗",
        "连续选「是吗」后应排回第一：{:?}",
        engine.preedit().candidates
    );
}

#[test]
fn 高频单字与个人bigram不锁死常见双字词() {
    // 复现真实词库 `uihz`（shi hou）批量回归场景：
    // 词库里有正常高频词「时候」(150k) 与「事后」(27.5k)，
    // 用户日常打字积累了大量单字「是」(20次)、「的→是」(8次)、「是→后」(8次)
    // 以及多次误选「是后」(7次) 和主动选「时候」(12次)。
    let dict = dict::testing::sample_dict_with(&[
        ("de", "的", 80_000_000),
        ("hou", "后", 1_443_420),
        ("shi hou", "时候", 150_054),
        ("shi hou", "事后", 27_529),
    ]);
    for _ in 0..20 {
        dict.note_used("是").unwrap();
    }
    for _ in 0..8 {
        dict.note_bigram("的", "是").unwrap();
        dict.note_bigram("是", "后").unwrap();
    }
    for _ in 0..7 {
        dict.note_used("是后").unwrap();
    }
    for _ in 0..12 {
        dict.note_used("时候").unwrap();
    }

    let scheme = DoublePinyin::new(Layout::preset("flypy").unwrap(), dict.syllables(), true);
    let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());

    // 1) 无上文打 uihz：「时候」(12次 + 150k) 必须稳压「是后」(7次 + 纯语料3.7k)
    type_letters(&mut engine, "uihz");
    assert_eq!(
        engine.preedit().candidates[0],
        "时候",
        "单字 bigram 不得把「是后」膨胀到 8000 万锁死「时候」：{:?}",
        engine.preedit().candidates
    );
    engine.on_key(key(KEY_ESCAPE));

    // 2) 上文是「的」再打 uihz（……的时候）：不得被 `segments[0] == "是"` 的「的→是」劫持
    type_letters(&mut engine, "de");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("的".into()));
    type_letters(&mut engine, "uihz");
    assert_eq!(
        engine.preedit().candidates[0],
        "时候",
        "上文「的」后打 uihz 不该被「的→是」劫持成「是后」：{:?}",
        engine.preedit().candidates
    );
}

#[test]
fn 数字选的是这一页的第几个() {
    let mut engine = engine();
    type_letters(&mut engine, "ni");
    let first_page_first = engine.preedit().candidates[0].clone();
    engine.on_key(key(KEY_DOWN)); // 翻到第 2 页
    let second_page_first = engine.preedit().candidates[0].clone();
    assert_ne!(first_page_first, second_page_first);
    // 按 1 上屏的是这一页的第 1 个，不是整池子的第 1 个
    assert_eq!(engine.on_key(key(0x31)), Action::Commit(second_page_first));
}

#[test]
fn 上下与page整页翻页_tab逐个选词() {
    let mut engine = engine();
    type_letters(&mut engine, "ni");
    // ↑↓ 与 PageUp/PageDown 整页翻页
    engine.on_key(key(KEY_DOWN));
    assert_eq!((engine.preedit().page, engine.preedit().selected), (1, 0));
    engine.on_key(key(KEY_PAGE_DOWN));
    assert_eq!((engine.preedit().page, engine.preedit().selected), (2, 0));
    engine.on_key(key(KEY_UP));
    assert_eq!((engine.preedit().page, engine.preedit().selected), (1, 0));
    engine.on_key(key(KEY_PAGE_UP));
    assert_eq!((engine.preedit().page, engine.preedit().selected), (0, 0));
    // Tab / Shift+Tab 逐个切换候选
    engine.on_key(key(KEY_TAB));
    assert_eq!((engine.preedit().page, engine.preedit().selected), (0, 1));
    engine.on_key(key(KEY_ISO_LEFT_TAB));
    assert_eq!((engine.preedit().page, engine.preedit().selected), (0, 0));
}

#[test]
fn 候选不够一页就没有页码() {
    // 一页放 20 个：`ni` 的候选（单字 + 分段）也就十来个，够一页
    let settings = Settings {
        limit: 20,
        ..Settings::default()
    };
    let mut engine = engine_with(settings);
    type_letters(&mut engine, "ni");
    let preedit = engine.preedit();
    assert_eq!(preedit.pages, 1);
    assert_eq!(preedit.page, 0);
    assert_eq!(preedit.candidates[0], "你");
}

#[test]
fn 数字直接选词上屏() {
    let mut engine = engine();
    type_letters(&mut engine, "ni");
    let third = engine.preedit().candidates[2].clone();
    assert_eq!(engine.on_key(key(0x33)), Action::Commit(third)); // '3'
    assert_eq!(engine.text(), "");
}

#[test]
fn 小键盘数字也能选词() {
    // NumLock 开着时小键盘 2 的 keysym 是 KP_2（0xffb2）：
    // 不认它的话这个键会漏给应用，在输入框里打出个 "2"
    let mut engine = engine();
    type_letters(&mut engine, "ni");
    let second = engine.preedit().candidates[1].clone();
    assert_eq!(engine.on_key(key(0xffb2)), Action::Commit(second));
    assert_eq!(engine.text(), "");
}

#[test]
fn 数字超出候选范围就什么都别发生() {
    // 一页只放 3 个：`ni` 的候选不止 3 个，按 9 该当没按过
    let settings = Settings {
        limit: 3,
        ..Settings::default()
    };
    let mut engine = engine_with(settings);
    type_letters(&mut engine, "ni");
    assert_eq!(engine.preedit().candidates.len(), 3);
    assert_eq!(engine.on_key(key(0x39)), Action::Swallow); // '9'
    assert_eq!(engine.text(), "ni"); // 没被提交，也没混进拼音
}

#[test]
fn 退格之后选中回到第一个() {
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    engine.on_key(key(KEY_TAB));
    assert_eq!(engine.preedit().selected, 1);
    engine.on_key(key(KEY_BACKSPACE));
    assert_eq!((engine.preedit().page, engine.preedit().selected), (0, 0));
}

#[test]
fn 退格删掉一个字符() {
    let mut engine = engine();
    type_letters(&mut engine, "nihaox");
    assert_eq!(text_of(engine.on_key(key(KEY_BACKSPACE))).unwrap(), "nihao");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好".into()));
}

#[test]
fn 查不到的词原样提交() {
    let mut engine = engine();
    type_letters(&mut engine, "abc");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("abc".into()));
}

#[test]
fn 大写字母是英文字符不进组词() {
    // 回归：以前大写会被 to_ascii_lowercase() 之后拿去查库，
    // 敲 NIHC 一路蹦出「你」「你好」，Caps Lock 打开跟没开一样
    let mut engine = engine();
    for keysym in [0x4e, 0x49, 0x48, 0x43] {
        // N I H C
        assert_eq!(engine.on_key(key(keysym)), Action::Forward);
        assert_eq!(engine.text(), "", "一个大写字母都不该进预编辑");
        assert!(engine.preedit().candidates.is_empty(), "更不该出候选");
    }
}

#[test]
fn 组词中敲大写不上屏而是留在选词框里() {
    // 回归：以前 `n` 之后按 Shift+N 会先上屏「你」再补个 N，变成"你N"；
    // 后来改成并进预编辑但清空候选导致选词框消失。
    // 现在应把原文留在选词框里（不出中文候选），空格原样上屏
    let mut engine = engine();
    assert_eq!(text_of(engine.on_key(key(0x6e))).unwrap(), "n");
    let action = engine.on_key(key(0x4e)); // Shift 或 Caps Lock 打出来的 N
    assert_eq!(
        text_of(action).unwrap(),
        "nN",
        "大写并进预编辑，不当候选上屏"
    );
    assert_eq!(
        engine.preedit().candidates,
        ["nN"],
        "掺了大写应在选词框保留原文，不消失也不出中文"
    );
    // 空格把这串原样上屏，不做任何转换
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("nN".into()));
    assert_eq!(engine.text(), "");
}

#[test]
fn 英文原文串里后面的字符也并进预编辑和选词框() {
    let mut engine = engine();
    for keysym in [0x6e, 0x4e, 0x32, 0x2f] {
        // n N 2 /
        engine.on_key(key(keysym));
    }
    assert_eq!(engine.text(), "nN2/");
    assert_eq!(engine.preedit().candidates, ["nN2/"]);
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("nN2/".into()),
        "数字和符号也得留在串里，不能被当成选词吃掉"
    );
}

#[test]
fn 大写之后接着打小写也保持原文显示在选词框() {
    let mut engine = engine();
    for ch in "nNihao".chars() {
        engine.on_key(key(ch as u32));
    }
    assert_eq!(engine.text(), "nNihao");
    assert_eq!(
        engine.preedit().candidates,
        ["nNihao"],
        "不再回头匹配中文，但选词框持续显示原文"
    );
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("nNihao".into())
    );
}

#[test]
fn 没在组词时大写照旧直接转发() {
    // 没有半截拼音挂着，大写字母直接转给应用最省事（Caps Lock 打英文）
    let mut engine = engine();
    for ch in "NIHAO".chars() {
        assert_eq!(engine.on_key(key(ch as u32)), Action::Forward);
    }
    assert_eq!(engine.text(), "", "不该起一个预编辑");
    assert!(engine.preedit().candidates.is_empty());
}

#[test]
fn 大写字母的抬起不会被吃掉() {
    // 没在组词 → 大写走转发；它的抬起也必须转发，不然应用那边按键状态错乱
    let mut engine = engine();
    assert_eq!(engine.on_key(key(0x4e)), Action::Forward);
    assert_eq!(
        engine.on_key(KeyInput {
            pressed: false,
            ..key(0x4e)
        }),
        Action::Forward
    );
}

#[test]
fn 回车提交不把回车给应用() {
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    assert_eq!(
        engine.on_key(key(KEY_RETURN)),
        Action::Commit("nihao".into())
    );
    // 提交之后 buffer 空了，回车再按就该转发出去
    assert_eq!(engine.on_key(key(KEY_RETURN)), Action::Forward);
}

#[test]
fn esc_取消组词且不转发() {
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    assert_eq!(
        engine.on_key(key(KEY_ESCAPE)),
        Action::UpdatePreedit(Preedit::default())
    );
    assert_eq!(engine.text(), "");
    // 取消之后再按空格：没内容，当普通空格转发
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Forward);
}
