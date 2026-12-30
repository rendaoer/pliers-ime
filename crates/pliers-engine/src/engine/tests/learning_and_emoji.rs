use super::*;

#[test]

fn 小鹤双拼打不能() {
    // 回归：以前 `ng` 这个码被「嗯」占着，bung 解成 `bu ng`，怎么打都出不来「不能」
    let dict = dict::testing::sample_dict();
    let scheme = DoublePinyin::new(Layout::preset("flypy").unwrap(), dict.syllables(), true);
    let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());
    type_letters(&mut engine, "bung");
    assert!(
        engine.preedit().candidates.contains(&"不能".to_string()),
        "候选是：{:?}",
        engine.preedit().candidates
    );
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("不能".into()));
}

#[test]
fn 用户选过的词下次排前面() {
    let mut engine = engine();
    type_letters(&mut engine, "ni");
    assert_eq!(engine.preedit().candidates[0], "你");
    engine.on_key(key(KEY_ESCAPE)); // 先取消这次组词，否则下面会接着往后打

    // 连选三次「泥」。注意每次都得重新找它在第几个 ——
    // 选过一次它就会往前挪，这正是要验的东西
    for _ in 0..3 {
        type_letters(&mut engine, "ni");
        let index = engine
            .preedit()
            .candidates
            .iter()
            .position(|word| word == "泥")
            .expect("候选中该有「泥」");
        engine.on_key(key(0x31 + index as u32)); // 数字键选它
    }

    type_letters(&mut engine, "ni");
    assert_eq!(
        engine.preedit().candidates[0],
        "泥",
        "选过三次的词该压过「你」排第一：{:?}",
        engine.preedit().candidates
    );
}

#[test]
fn 记住相邻词后下次按上文优先排() {
    let mut engine = engine();
    // 先选一次「好」让它的全局权重高于「号」（好 1.925M > 号 1.5M）
    type_letters(&mut engine, "hao");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("好".into()));
    // 回车打断上文
    assert_eq!(engine.on_key(key(KEY_RETURN)), Action::Forward);

    // 打「你」再选第二项「号」：记下 bigram「你 → 号」
    type_letters(&mut engine, "ni");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你".into()));
    type_letters(&mut engine, "hao");
    assert_eq!(engine.on_key(key(0x32)), Action::Commit("号".into()));

    // 没有上文时，全局第一名仍是「好」
    assert_eq!(engine.on_key(key(KEY_RETURN)), Action::Forward);
    type_letters(&mut engine, "hao");
    assert_eq!(engine.preedit().candidates[0], "好");
    engine.on_key(key(KEY_ESCAPE));

    // 刚打完「你」再打 hao，按上文优先出「号」
    type_letters(&mut engine, "ni");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你".into()));
    type_letters(&mut engine, "hao");
    assert_eq!(engine.preedit().candidates[0], "号");
}

#[test]
fn 上文加权不把分段候选顶到整词前面() {
    let mut engine = engine();
    // 连续两次选「你」，记下「你 → 你」
    type_letters(&mut engine, "ni");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你".into()));
    type_letters(&mut engine, "ni");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你".into()));

    // 再打 nihao 时，整词「你好」绝不能被分段候选「你」压到后面
    type_letters(&mut engine, "nihao");
    assert_eq!(engine.preedit().candidates[0], "你好");
}

#[test]
fn 联想默认关闭() {
    let dict = dict::testing::sample_dict();
    dict.note_bigram("你", "好").unwrap();
    let scheme = FullPinyin::new(dict.syllables(), true);
    let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());

    type_letters(&mut engine, "ni");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你".into()));
}

#[test]
fn 开启联想后上屏立刻出下词() {
    let dict = dict::testing::sample_dict();
    dict.note_bigram("你", "好").unwrap();
    let scheme = FullPinyin::new(dict.syllables(), true);
    let mut engine = Engine::new(
        dict,
        Box::new(scheme),
        Settings {
            predict: true,
            ..Settings::default()
        },
    );

    type_letters(&mut engine, "ni");
    let Action::CommitAndContinue(text, rest) = engine.on_key(key(KEY_SPACE)) else {
        panic!("开启联想后该带着下一词候选返回 CommitAndContinue");
    };
    assert_eq!(text, "你");
    assert_eq!(rest.text, "");
    assert_eq!(rest.candidates, ["好"]);
}

#[test]
fn 联想时按数字和空格上屏_按回车和退格退掉并转发() {
    let dict = dict::testing::sample_dict();
    dict.note_bigram("你", "好").unwrap();
    dict.note_bigram("你", "号").unwrap();
    dict.note_bigram("你", "号").unwrap();
    dict.note_bigram("号", "吗").unwrap();
    let scheme = FullPinyin::new(dict.syllables(), true);
    let mut engine = Engine::new(
        dict,
        Box::new(scheme),
        Settings {
            predict: true,
            ..Settings::default()
        },
    );

    // 1) 上屏「你」后出联想 ["号", "好"]，Shift 修饰键 + Tab/Shift+Tab 不退掉联想
    type_letters(&mut engine, "ni");
    let Action::CommitAndContinue(_, rest) = engine.on_key(key(KEY_SPACE)) else {
        panic!("该弹出联想");
    };
    assert_eq!(rest.candidates, ["号", "好"]);
    let Action::UpdatePreedit(p) = engine.on_key(key(KEY_TAB)) else {
        panic!("Tab 该挪选中项");
    };
    assert_eq!(p.selected, 1);
    assert_eq!(engine.on_key(key(0xffe1)), Action::Forward);
    let Action::UpdatePreedit(p) = engine.on_key(key(KEY_ISO_LEFT_TAB)) else {
        panic!("Shift+Tab 该退回第一项");
    };
    assert_eq!(p.selected, 0);

    // 数字 1 选「号」，顺着链出「吗」；再按空格上屏「吗」
    let Action::CommitAndContinue(text, rest) = engine.on_key(key(0x31)) else {
        panic!("数字 1 该选联想词并链出下一词");
    };
    assert_eq!(text, "号");
    assert_eq!(rest.candidates, ["吗"]);
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("吗".into()));

    // 2) 回车 / 退格：退掉联想并原样转发（不吐多余文本）
    type_letters(&mut engine, "ni");
    assert!(matches!(
        engine.on_key(key(KEY_SPACE)),
        Action::CommitAndContinue(..)
    ));
    assert_eq!(
        engine.on_key(key(KEY_RETURN)),
        Action::CommitAndForward(String::new())
    );
    assert!(engine.preedit().candidates.is_empty());

    type_letters(&mut engine, "ni");
    assert!(matches!(
        engine.on_key(key(KEY_SPACE)),
        Action::CommitAndContinue(..)
    ));
    assert_eq!(
        engine.on_key(key(KEY_BACKSPACE)),
        Action::CommitAndForward(String::new())
    );
    assert!(engine.preedit().candidates.is_empty());

    // 3) 中文标点：退掉联想并直接打全角标点
    type_letters(&mut engine, "ni");
    assert!(matches!(
        engine.on_key(key(KEY_SPACE)),
        Action::CommitAndContinue(..)
    ));
    assert_eq!(engine.on_key(key(0x2c)), Action::Commit("，".into()));
    assert!(engine.preedit().candidates.is_empty());

    // 4) 敲字母：直接进入新一轮组词（并保留上文），Esc 取消
    type_letters(&mut engine, "ni");
    assert!(matches!(
        engine.on_key(key(KEY_SPACE)),
        Action::CommitAndContinue(..)
    ));
    let Action::UpdatePreedit(p) = engine.on_key(key('m' as u32)) else {
        panic!("敲字母该进入正常组词");
    };
    assert_eq!(p.text, "m");
    assert!(matches!(
        engine.on_key(key(KEY_ESCAPE)),
        Action::UpdatePreedit(_)
    ));

    // 5) Del 删掉联想搭配
    type_letters(&mut engine, "ni");
    assert!(matches!(
        engine.on_key(key(KEY_SPACE)),
        Action::CommitAndContinue(..)
    ));
    let Action::UpdatePreedit(p) = engine.on_key(key(KEY_DELETE)) else {
        panic!("Del 该删掉当前联想词");
    };
    assert_eq!(p.candidates, ["好"]);
    let Action::UpdatePreedit(p) = engine.on_key(key(KEY_DELETE)) else {
        panic!("再按 Del 删空联想");
    };
    assert!(p.candidates.is_empty());

    // 删空后再打「你」就不会再弹联想了
    type_letters(&mut engine, "ni");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你".into()));
}

#[test]
fn 整句上屏学习内部词段搭配并保留尾词为上文() {
    let mut engine = engine();
    // nihaoma 走 Viterbi 拼成「你好」+「吗」
    type_letters(&mut engine, "nihaoma");
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("你好吗".into())
    );
    assert_eq!(
        engine.dict.bigram_count("你好", "吗"),
        1,
        "整句上屏应学会内部词段 bigram"
    );
    assert_eq!(
        engine.prev_word.as_deref(),
        Some("吗"),
        "上文应更新为整句最后一个词段而不是整句本身"
    );
}

#[test]
fn 全拼组词中支持撇号隔音且句外仍打中文引号() {
    let mut engine = engine();
    // 未组词时 `'` 照常打中文单引号
    assert_eq!(engine.on_key(key('\'' as u32)), Action::Commit("‘".into()));

    // 组词中 `ni'hao` 吃进 buffer 并精准查「你好」
    type_letters(&mut engine, "ni'hao");
    assert_eq!(engine.text(), "ni'hao");
    assert_eq!(engine.preedit().candidates[0], "你好");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好".into()));
}

#[test]
fn 冷启动静态联想开箱即用且支持按_del_屏蔽单条() {
    let dict = dict::testing::sample_dict();
    let scheme = FullPinyin::new(dict.syllables(), true);
    let mut engine = Engine::new(
        dict,
        Box::new(scheme),
        Settings {
            predict: true,
            ..Settings::default()
        },
    );
    // 个人 bigram 为空时，上屏「我」立刻弹出内置静态联想
    type_letters(&mut engine, "wo");
    let Action::CommitAndContinue(text, rest) = engine.on_key(key(KEY_SPACE)) else {
        panic!("冷启动开启联想后上屏「我」应弹出静态联想");
    };
    assert_eq!(text, "我");
    assert!(!rest.candidates.is_empty());
    let first = rest.candidates[0].clone();

    // 按 Del 屏蔽第一条静态联想词，下一轮不再出现
    let Action::UpdatePreedit(after) = engine.on_key(key(KEY_DELETE)) else {
        panic!("Del 应刷新静态联想列表");
    };
    assert!(!after.candidates.contains(&first), "{after:?}");
}

#[test]
fn 隐私模式与敏感输入框不写入用户数据() {
    // 1) 全局关闭 engine.learn：正常打字选词，但 user_word / user_bigram / user_phrase 均为 0
    let dict = dict::testing::sample_dict();
    let scheme = FullPinyin::new(dict.syllables(), true);
    let mut engine = Engine::new(
        dict,
        Box::new(scheme),
        Settings {
            learn: false,
            ..Settings::default()
        },
    );
    type_letters(&mut engine, "nihaoma");
    assert!(matches!(
        pick(&mut engine, "你好"),
        Action::CommitAndContinue(..)
    ));
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("吗".into()));
    let stats = engine.dict.user_stats().unwrap();
    assert_eq!(
        (stats.words, stats.phrases, stats.bigrams),
        (0, 0, 0),
        "隐私模式下不应向 user.db 写入任何学习数据：{stats:?}"
    );

    // 2) 开启学习但处于敏感输入框（如浏览器无痕窗口）：不写库且不留存 prev_word
    let dict = dict::testing::sample_dict();
    let scheme = FullPinyin::new(dict.syllables(), true);
    let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());
    engine.set_sensitive(true);
    type_letters(&mut engine, "nihaoma");
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("你好吗".into())
    );
    assert!(engine.prev_word.is_none(), "敏感输入框不该留存跨框上文");
    let stats = engine.dict.user_stats().unwrap();
    assert_eq!((stats.words, stats.phrases, stats.bigrams), (0, 0, 0));

    // 离开敏感框后恢复正常学习
    engine.set_sensitive(false);
    type_letters(&mut engine, "nihao");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好".into()));
    assert_eq!(engine.dict.user_stats().unwrap().words, 1);
}

#[test]
fn 常用系统与品牌词支持小写与大小写混合补全() {
    let mut engine = engine();
    // 全小写输入 ios / linux / macos：直接给出规范大小写
    type_letters(&mut engine, "ios");
    assert_eq!(engine.preedit().candidates[0], "iOS");
    engine.on_key(key(KEY_ESCAPE));

    type_letters(&mut engine, "linux");
    assert_eq!(engine.preedit().candidates[0], "Linux");
    engine.on_key(key(KEY_ESCAPE));

    type_letters(&mut engine, "macos");
    assert_eq!(engine.preedit().candidates[0], "macOS");
    engine.on_key(key(KEY_ESCAPE));

    // 组词中混入大写（如 nixO / iO）：原文居首位，紧随规范大小写补全 NixOS / iOS
    for ch in "nixO".chars() {
        engine.on_key(KeyInput::press(Key::Char(ch)));
    }
    assert_eq!(engine.preedit().candidates[0], "nixO");
    assert!(
        engine.preedit().candidates.contains(&"NixOS".to_string()),
        "{:?}",
        engine.preedit().candidates
    );
    engine.on_key(key(KEY_ESCAPE));

    // 对带大小写的英文词库词按 Del：不删除、不拉黑，保留在候选中
    type_letters(&mut engine, "ios");
    assert_eq!(engine.preedit().candidates[0], "iOS");
    assert!(matches!(engine.on_key(key(KEY_DELETE)), Action::Notice(_)));
    assert!(
        engine.preedit().candidates.contains(&"iOS".to_string()),
        "{:?}",
        engine.preedit().candidates
    );
}

#[test]
fn 注入字形过滤器后自动跳过无字形的极生僻字候选() {
    let dict = dict::testing::sample_dict_with(&[
        ("en", "恩", 52_718),
        ("en", "摁", 30_518),
        ("en", "𤫹", 2),
        ("en", "𤇯", 2),
    ]);
    let scheme = FullPinyin::new(dict.syllables(), true);
    let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());
    // 模拟标准中文字体不支持 Plane-2 扩 B 生僻字
    engine.set_glyph_filter(Some(Box::new(|s: &str| {
        s.chars().all(|ch| (ch as u32) <= 0xFFFF)
    })));
    type_letters(&mut engine, "en");
    let cands = engine.preedit().candidates.clone();
    assert_eq!(cands, ["恩", "摁"], "无字形生僻字应被过滤：{cands:?}");
}

#[test]
fn 多音字选词按读音隔离不跨读音污染() {
    let dict = dict::testing::sample_dict_with(&[
        ("ne", "呢", 1_365_343),
        ("de", "的", 80_000_000),
        ("di", "地", 610_459),
        ("di", "的", 712),
    ]);
    let scheme = FullPinyin::new(dict.syllables(), true);
    let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());

    // 连续在 ne 下选 10 次「呢」、在 de 下选 10 次「的」
    for _ in 0..10 {
        type_letters(&mut engine, "ne");
        assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("呢".into()));
        type_letters(&mut engine, "de");
        assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("的".into()));
    }

    // 敲 ni 首位依然是「你」，敲 di 首位依然是「地」，不被「呢/的」污染
    type_letters(&mut engine, "ni");
    assert_eq!(
        engine.preedit().candidates[0],
        "你",
        "{:?}",
        engine.preedit().candidates
    );
    engine.on_key(key(KEY_ESCAPE));

    type_letters(&mut engine, "di");
    assert_eq!(
        engine.preedit().candidates[0],
        "地",
        "{:?}",
        engine.preedit().candidates
    );
    engine.on_key(key(KEY_ESCAPE));

    // 显式在 ni 下选 3 次「泥」，ni 下正常调频；按 Del 清掉 ni 偏好后立刻恢复「你」，且不影响 ne 下的「呢」
    for _ in 0..3 {
        type_letters(&mut engine, "ni");
        assert_eq!(pick(&mut engine, "泥"), Action::Commit("泥".into()));
    }
    type_letters(&mut engine, "ni");
    assert_eq!(engine.preedit().candidates[0], "泥");
    engine.on_key(key(KEY_DELETE));
    assert_eq!(engine.preedit().candidates[0], "你");
    engine.on_key(key(KEY_ESCAPE));
    assert_eq!(engine.dict.boost_count_for("ne", "呢"), 10);
}

#[test]
fn 表情词包支持全拼双拼与英文关键词触发() {
    let dir = std::env::temp_dir().join(format!("pliers-emoji-eng-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let packs_dir = dir.join("packs");
    let user_path = dir.join("user.db");

    let base_src = dir.join("base.txt");
    std::fs::write(&base_src, "赞\tzan\t66000\n暂\tzan\t47000\n").unwrap();
    let (base_db, _) = packs::import_pinyin_pack(&packs_dir, "cn-base", &[base_src]).unwrap();
    let emoji_spec = packs::find_spec("cn-emoji").unwrap();
    let (emoji_db, _) = packs::install_builtin_pinyin_pack(&packs_dir, emoji_spec).unwrap();

    // 1) 全拼 `zan` 出 👍 且「赞」保持第 1；英文 `fire` / `ok` / `rocket` 出对应表情且英文词保持第 1
    let dict =
        Dict::open_with_packs(None, &[base_db.clone(), emoji_db.clone()], &user_path).unwrap();
    let scheme = FullPinyin::new(dict.syllables(), true);
    let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());

    type_letters(&mut engine, "zan");
    assert_eq!(engine.preedit().candidates[0], "赞");
    assert!(engine.preedit().candidates.contains(&"👍".to_string()));
    engine.on_key(key(KEY_ESCAPE));

    for (word, emoji) in [
        ("ok", "👌"),
        ("fire", "🔥"),
        ("rocket", "🚀"),
        ("bug", "🐛"),
    ] {
        type_letters(&mut engine, word);
        assert_eq!(
            engine.preedit().candidates[0],
            word,
            "{:?}",
            engine.preedit().candidates
        );
        assert!(
            engine.preedit().candidates.contains(&emoji.to_string()),
            "打 {word} 应出表情 {emoji}：{:?}",
            engine.preedit().candidates
        );
        engine.on_key(key(KEY_ESCAPE));
    }

    // 2) 小鹤双拼 `zj` 同样出 👍
    let dict2 = Dict::open_with_packs(None, &[base_db, emoji_db], &user_path).unwrap();
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), dict2.syllables(), true);
    let mut flypy_engine = Engine::new(dict2, Box::new(flypy), Settings::default());
    type_letters(&mut flypy_engine, "zj");
    assert_eq!(flypy_engine.preedit().candidates[0], "赞");
    assert!(
        flypy_engine
            .preedit()
            .candidates
            .contains(&"👍".to_string())
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 敏感输入框按删除键不清除普通窗口的个人调频() {
    let mut engine = engine();
    engine.dict.note_used_for("ni", "你").unwrap();
    engine.set_sensitive(true);
    type_letters(&mut engine, "ni");
    assert!(matches!(engine.on_key(key(KEY_DELETE)), Action::Notice(_)));
    assert_eq!(engine.dict.boost_count_for("ni", "你"), 1);
}
