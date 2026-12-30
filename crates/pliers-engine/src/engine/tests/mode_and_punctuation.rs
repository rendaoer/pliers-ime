use super::*;

#[test]

fn 没在组词时空格方向键数字都转发() {
    let mut engine = engine();
    for keysym in [KEY_SPACE, KEY_DOWN, KEY_UP, KEY_TAB, 0x31] {
        assert_eq!(engine.on_key(key(keysym)), Action::Forward);
    }
}

#[test]
fn 快捷键一律转发() {
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    let ctrl_a = KeyInput {
        shortcut: true,
        ..key(0x61)
    };
    assert_eq!(engine.on_key(ctrl_a), Action::Forward);
    // 预编辑串没被影响
    assert_eq!(engine.text(), "nihao");
}

#[test]
fn 没有输入框时全部转发() {
    let mut engine = engine();
    let inactive = KeyInput {
        active: false,
        ..key(0x61)
    };
    assert_eq!(engine.on_key(inactive), Action::Forward);
    assert_eq!(engine.text(), "");
}

#[test]
fn 吃掉的键连抬起一起吃掉() {
    let mut engine = engine();
    let mut pressed = key(0x61);
    pressed.keycode = 30;
    assert!(matches!(engine.on_key(pressed), Action::UpdatePreedit(_)));

    let released = KeyInput {
        pressed: false,
        ..pressed
    };
    assert_eq!(engine.on_key(released), Action::Swallow);
    // 再抬一次就没有账可销了，转发出去
    assert_eq!(engine.on_key(released), Action::Forward);
}

#[test]
fn 上屏之后那个键的抬起照样吃掉() {
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    let mut space = key(KEY_SPACE);
    space.keycode = 57;
    assert_eq!(engine.on_key(space), Action::Commit("你好".into()));
    assert_eq!(
        engine.on_key(KeyInput {
            pressed: false,
            ..space
        }),
        Action::Swallow
    );
}

#[test]
fn 没吃过的键抬起要转发() {
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    let shift_up = KeyInput {
        key: Key::Shift,
        pressed: false,
        ..key(0)
    };
    assert_eq!(engine.on_key(shift_up), Action::Forward);
}

#[test]
fn reset_清空组词和账本() {
    let mut engine = engine();
    let mut pressed = key(0x61);
    pressed.keycode = 30;
    engine.on_key(pressed);
    engine.reset();
    assert_eq!(engine.text(), "");
    assert_eq!(engine.preedit().selected, 0);
    assert_eq!(
        engine.on_key(KeyInput {
            pressed: false,
            ..pressed
        }),
        Action::Forward
    );
}

#[test]
fn ctrl_空格切到英文() {
    let mut engine = engine();
    assert_eq!(engine.mode(), Mode::Chinese);

    // 切到英文：切换键本身不给应用
    assert_eq!(engine.on_key(ctrl_space()), Action::Swallow);
    assert_eq!(engine.mode(), Mode::English);

    // 英文模式下打什么都原样转发，一个字都不进组词
    for ch in "hello".chars() {
        assert_eq!(engine.on_key(key(ch as u32)), Action::Forward);
    }
    assert_eq!(engine.text(), "");
    assert!(engine.preedit().candidates.is_empty());
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Forward);

    // 再按一次切回中文，照常组词
    assert_eq!(engine.on_key(ctrl_space()), Action::Swallow);
    assert_eq!(engine.mode(), Mode::Chinese);
    type_letters(&mut engine, "ni");
    assert_eq!(engine.preedit().candidates[0], "你");
}

#[test]
fn 切换的时候正在组的词先上屏() {
    // 回归：以前切中英文直接 clear_composing()，打了一半的 nihao 就凭空消失了
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    assert_eq!(
        engine.on_key(ctrl_space()),
        Action::Commit("nihao".into()),
        "打了一半的字母要先上屏（原始拼音，不做转换）"
    );
    assert_eq!(engine.mode(), Mode::English);
    assert_eq!(engine.text(), "", "上屏之后预编辑要清干净");
    assert!(engine.preedit().candidates.is_empty());
}

#[test]
fn 轻按_shift_切换时半截拼音也上屏且_shift_抬起照旧转发() {
    let settings = Settings {
        toggle_keys: ToggleKeys::parse(&["shift".to_string()]).unwrap(),
        ..Default::default()
    };
    let mut engine = engine_with(settings);
    type_letters(&mut engine, "ni");
    engine.on_key(key(0xffe1)); // Shift 按下
    assert_eq!(
        engine.on_key(KeyInput {
            pressed: false,
            ..key(0xffe1)
        }),
        Action::CommitAndForward("ni".into()),
        "先上屏，再把 Shift 抬起转给应用"
    );
    assert_eq!(engine.mode(), Mode::English);
    assert_eq!(engine.text(), "");
}

#[test]
fn 中文标点_组词中一边上屏一边打全角() {
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    // `,` 在中文标点打开时是标点（不是翻页键）：候选和标点一起上屏
    assert_eq!(
        engine.on_key(key(0x2c)),
        Action::Commit("你好，".into()),
        "该一步到位，不用转发原键"
    );
    assert_eq!(engine.text(), "");
    // 键的抬起照样吃掉（按下没转给应用，抬起也不能转）
    assert_eq!(
        engine.on_key(KeyInput {
            pressed: false,
            ..key(0x2c)
        }),
        Action::Swallow
    );
}

#[test]
fn 中文标点_没组词时也打全角() {
    let mut engine = engine();
    for (keysym, want) in [
        (0x2c, "，"),
        (0x2e, "。"),
        (0x3f, "？"),
        (0x21, "！"),
        (0x3b, "；"),
        (0x3a, "："),
        (0x28, "（"),
        (0x5f, "——"),
        (0x5e, "……"),
        (0x24, "￥"),
    ] {
        assert_eq!(engine.on_key(key(keysym)), Action::Commit(want.into()));
    }
    // 表里没有的照旧转发
    assert_eq!(engine.on_key(key(0x2d)), Action::Forward); // '-'
    assert_eq!(engine.on_key(key(0x40)), Action::Forward); // '@'
}

#[test]
fn 中文双引号和单引号成对交替输出() {
    let mut engine = engine();
    // 连续双引号：左 → 右 → 左 → 右
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('"'))),
        Action::Commit("“".into())
    );
    type_letters(&mut engine, "nihao");
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('"'))),
        Action::Commit("你好”".into())
    );
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('"'))),
        Action::Commit("“".into())
    );
    // 中途切到英文打字再切回中文，引号配对状态保持不断
    engine.on_key(ctrl_space());
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('a'))),
        Action::Forward
    );
    engine.on_key(ctrl_space());
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('"'))),
        Action::Commit("”".into())
    );

    // 连续单引号：左 → 右
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('\''))),
        Action::Commit("‘".into())
    );
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('\''))),
        Action::Commit("’".into())
    );

    // 失焦重置后从左引号重新开始
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('"'))),
        Action::Commit("“".into())
    );
    engine.reset();
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('"'))),
        Action::Commit("“".into())
    );

    // 刚打出左引号立刻按退格删除：状态应回滚，下次仍出左引号
    assert_eq!(engine.on_key(key(KEY_BACKSPACE)), Action::Forward);
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('"'))),
        Action::Commit("“".into())
    );
    // 中间打了字再按退格不回滚，正常配对出右引号
    type_letters(&mut engine, "nihao");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好".into()));
    assert_eq!(engine.on_key(key(KEY_BACKSPACE)), Action::Forward);
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('"'))),
        Action::Commit("”".into())
    );
}

#[test]
fn 中文模式下数字后的点与冒号保持半角() {
    let mut engine = engine();
    // 0.8.1
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('0'))),
        Action::Forward
    );
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('.'))),
        Action::Forward
    );
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('8'))),
        Action::Forward
    );
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('.'))),
        Action::Forward
    );
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('1'))),
        Action::Forward
    );

    // 12:30
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('2'))),
        Action::Forward
    );
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char(':'))),
        Action::Forward
    );
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('3'))),
        Action::Forward
    );
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('0'))),
        Action::Forward
    );

    // 普通中文上屏后的 `.` 和 `:` 仍正常转全角句号/冒号
    type_letters(&mut engine, "nihao");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好".into()));
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char('.'))),
        Action::Commit("。".into())
    );
    assert_eq!(
        engine.on_key(KeyInput::press(Key::Char(':'))),
        Action::Commit("：".into())
    );
}

#[test]
fn del_可清掉词库词的个人调频并屏蔽非词库整句() {
    // 1) 词库词被误选顶到首位后，按 Del 清掉 user_word 偏好，立刻恢复默认顺序
    let mut engine = engine();
    for _ in 0..4 {
        type_letters(&mut engine, "nihao");
        let idx = engine
            .preedit()
            .candidates
            .iter()
            .position(|c| c == "妮好")
            .unwrap();
        engine.on_key(KeyInput::press(Key::Char((b'1' + idx as u8) as char)));
    }
    type_letters(&mut engine, "nihao");
    assert_eq!(engine.preedit().candidates[0], "妮好");
    let Action::UpdatePreedit(after) = engine.on_key(key(KEY_DELETE)) else {
        panic!("有个人调频的词库词按 Del 应清掉偏好并刷新候选");
    };
    assert_eq!(after.candidates[0], "你好", "{after:?}");
    // 再按一次 Del（此时「你好」无个人调频）：仍提示删不了
    assert!(matches!(engine.on_key(key(KEY_DELETE)), Action::Notice(_)));
    engine.on_key(key(KEY_ESCAPE));

    // 2) 非词库整句候选（如「是后」）：按 Del 清调频 + 内部 bigram 恢复权重，不写黑名单
    let dict =
        dict::testing::sample_dict_with(&[("hou", "后", 1_443_420), ("shi hou", "时候", 150_054)]);
    dict.note_used("是后").unwrap();
    dict.note_bigram("是", "后").unwrap();
    let scheme = DoublePinyin::new(Layout::preset("flypy").unwrap(), dict.syllables(), true);
    let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());
    type_letters(&mut engine, "uihz");
    let idx = engine
        .preedit()
        .candidates
        .iter()
        .position(|c| c == "是后")
        .expect("候选中应有整句「是后」");
    for _ in 0..idx {
        engine.on_key(key(KEY_TAB));
    }
    let Action::UpdatePreedit(after) = engine.on_key(key(KEY_DELETE)) else {
        panic!("有个人调频的非词库整句按 Del 应清偏好并刷新候选");
    };
    assert_eq!(after.candidates[0], "时候", "{after:?}");
    assert_eq!(engine.dict.bigram_count("是", "后"), 0);
    assert!(engine.dict.hidden("uihz").is_empty(), "Del 不应写入黑名单");
}

#[test]
fn 关掉中文标点就还是半角() {
    let settings = Settings {
        chinese_punctuation: false,
        page_keys: PageKeys::parse(&["arrows".into(), "page".into(), "comma_period".into()])
            .unwrap(),
        ..Default::default()
    };
    let mut engine = engine_with(settings);
    // 组词中且开启 comma_period 时 `,` 是翻页键
    type_letters(&mut engine, "nihao");
    assert!(matches!(engine.on_key(key(0x2c)), Action::UpdatePreedit(_)));
    // 没组词时标点原样转发
    let mut idle = no_punct_engine();
    assert_eq!(idle.on_key(key(0x2c)), Action::Forward);
    assert_eq!(idle.on_key(key(0x3f)), Action::Forward);
}

#[test]
fn 英文模式不换标点() {
    let mut engine = engine();
    engine.on_key(ctrl_space()); // 切英文
    assert_eq!(engine.on_key(key(0x2c)), Action::Forward);
}

#[test]
fn 组词中敲符号先上屏再转发() {
    // 回归：以前符号直接转发，屏幕上会变成 ",你好"
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    assert_eq!(
        engine.on_key(key(0x2f)), // '/'
        Action::CommitAndForward("你好".into())
    );
    assert_eq!(engine.text(), "", "符号一来，这次组词就结束了");
    assert!(engine.preedit().candidates.is_empty());

    // 符号自己的抬起没有进账本 —— 按下抬起都要原样给应用，不然插不进字符
    assert_eq!(
        engine.on_key(KeyInput {
            pressed: false,
            ..key(0x2f)
        }),
        Action::Forward
    );
}

#[test]
fn 组词中敲符号上屏的是选中的那个候选() {
    let mut engine = engine();
    type_letters(&mut engine, "hel");
    engine.on_key(key(KEY_TAB)); // 单页内换到第二个候选
    let second = engine.preedit().candidates[1].clone();
    assert_eq!(
        engine.on_key(key(0x30)), // '0'：不选词，当符号
        Action::CommitAndForward(second)
    );
}

#[test]
fn 功能键不会把拼音提前上屏() {
    // F1 / F2 / Insert 这些键不产生字符，照旧原样转发，组词不受影响
    //（Home / End 用于编码光标跳首尾，Del 用于删右侧字符或重置候选权重）
    let mut engine = engine();
    type_letters(&mut engine, "ni");
    for keysym in [0xffbe, 0xffbf, 0xff63] {
        assert_eq!(engine.on_key(key(keysym)), Action::Forward);
        assert_eq!(engine.text(), "ni");
    }
}

#[test]
fn 没在组词时符号照旧直接转发() {
    let mut engine = engine();
    assert_eq!(engine.on_key(key(0x23)), Action::Forward); // '#'
    assert_eq!(engine.on_key(key(0x30)), Action::Forward); // '0'
}

#[test]
fn 切模式时没在组词就悄悄吃掉切换键() {
    let mut engine = engine();
    assert_eq!(engine.on_key(ctrl_space()), Action::Swallow);
    assert_eq!(engine.mode(), Mode::English);
}

#[test]
fn take_raw_交出半截拼音并清干净() {
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    assert_eq!(engine.take_raw().as_deref(), Some("nihao"));
    assert_eq!(engine.text(), "");
    assert_eq!(engine.take_raw(), None, "没在组词时返回 None");
}

#[test]
fn 切换键的抬起也吃掉() {
    let mut engine = engine();
    let mut pressed = ctrl_space();
    pressed.keycode = 57;
    assert_eq!(engine.on_key(pressed), Action::Swallow);
    assert_eq!(
        engine.on_key(KeyInput {
            pressed: false,
            ..pressed
        }),
        Action::Swallow,
        "不然应用会收到没按下过的空格抬起"
    );
}

#[test]
fn alt_空格不算切换键() {
    let mut engine = engine();
    // Alt+空格在很多应用里是窗口菜单，不能抢
    let alt_space = KeyInput {
        shortcut: true,
        ctrl: false,
        ..key(KEY_SPACE)
    };
    assert_eq!(engine.on_key(alt_space), Action::Forward);
    assert_eq!(engine.mode(), Mode::Chinese);
}

#[test]
fn 轻按_shift_切换但组合键不算() {
    let settings = Settings {
        toggle_keys: ToggleKeys::parse(&["shift".to_string()]).unwrap(),
        ..Default::default()
    };
    let mut engine = engine_with(settings);
    let shift_up = KeyInput {
        pressed: false,
        ..key(0xffe1)
    };

    // 轻按一下：按下和抬起之间没别的东西 → 切换
    engine.on_key(key(0xffe1));
    engine.on_key(shift_up);
    assert_eq!(engine.mode(), Mode::English);

    // Shift+A 这种组合：中间按了 a → 不算轻按
    engine.on_key(key(0xffe1));
    engine.on_key(key(0x61));
    engine.on_key(shift_up);
    assert_eq!(engine.mode(), Mode::English, "组合键不该切成中文");
}

#[test]
fn 切到英文之后换窗口还是英文() {
    let mut engine = engine();
    engine.on_key(ctrl_space());
    engine.reset(); // 焦点换到别的应用
    assert_eq!(engine.mode(), Mode::English, "模式不该被失焦重置");
}

#[test]
fn 轻按_shift_支持区分左右键与按住超时防误触() {
    // 1. 仅允许左 Shift 切换：右 Shift 不触发
    let settings = Settings {
        toggle_keys: ToggleKeys::parse(&["lshift".to_string()]).unwrap(),
        shift_tap_ms: 300,
        ..Default::default()
    };
    let mut engine = engine_with(settings);
    let rshift_down = key(crate::key::xkb::SHIFT_R);
    let rshift_up = KeyInput {
        pressed: false,
        ..rshift_down
    };
    engine.on_key(rshift_down);
    engine.on_key(rshift_up);
    assert_eq!(
        engine.mode(),
        Mode::Chinese,
        "仅配 lshift 时右 Shift 不应切换"
    );

    let lshift_down = key(crate::key::xkb::SHIFT_L);
    let lshift_up = KeyInput {
        pressed: false,
        ..lshift_down
    };
    engine.on_key(lshift_down);
    engine.on_key(lshift_up);
    assert_eq!(engine.mode(), Mode::English, "轻按左 Shift 应切换成功");

    // 2. 超时防误触：把阈值设为 20ms，按住 40ms 后松开不应切换
    let slow_settings = Settings {
        toggle_keys: ToggleKeys::parse(&["shift".to_string()]).unwrap(),
        shift_tap_ms: 20,
        ..Default::default()
    };
    let mut slow_engine = engine_with(slow_settings);
    slow_engine.on_key(lshift_down);
    std::thread::sleep(std::time::Duration::from_millis(40));
    slow_engine.on_key(lshift_up);
    assert_eq!(
        slow_engine.mode(),
        Mode::Chinese,
        "按住 Shift 超过 shift_tap_ms 后松手不应误切"
    );
}
