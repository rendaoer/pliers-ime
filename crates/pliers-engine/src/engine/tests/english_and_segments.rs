use super::*;

#[test]
fn 打英文单词会给补全() {
    let mut engine = engine();
    type_letters(&mut engine, "hel");
    let candidates = engine.preedit().candidates.clone();
    assert_eq!(candidates[0], "help", "补全按词频排：{candidates:?}");
    assert!(candidates.contains(&"hello".to_string()), "{candidates:?}");
    assert!(
        candidates.contains(&"held".to_string()),
        "打到一半就该看见高频书面词：{candidates:?}"
    );
    // 空格上屏的是选中的补全（想原样上屏就按回车，或者把词打完）
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("help".into()));
    assert_eq!(engine.text(), "");
}

#[test]
fn 打全的英文词第一个就是它() {
    let mut engine = engine();
    type_letters(&mut engine, "hello");
    assert_eq!(engine.preedit().candidates[0], "hello");
    assert_eq!(
        engine.on_key(key(KEY_SPACE)),
        Action::Commit("hello".into())
    );

    // 即使先选过多次 NixOS，再打 `nix` 时精确匹配的 `nix` 仍排在 `NixOS` 前面
    for _ in 0..3 {
        type_letters(&mut engine, "nixo");
        assert_eq!(
            engine.on_key(key(KEY_SPACE)),
            Action::Commit("NixOS".into())
        );
    }
    type_letters(&mut engine, "nix");
    assert_eq!(
        engine.preedit().candidates[0],
        "nix",
        "精确匹配 nix 应排在 NixOS 前面：{:?}",
        engine.preedit().candidates
    );
    assert!(
        engine.preedit().candidates.contains(&"NixOS".to_string()),
        "{:?}",
        engine.preedit().candidates
    );
}

#[test]
fn 词表里没有的就原样上屏() {
    // 英文候选不是"万能兜底"：词表里没有、拼音也切不动，就只剩原文。
    // 但候选框**不能空着** —— 把原文贴成一个候选，空格照样把它交出去
    //（不能凭空吞掉，也不能让用户觉得输入法没反应）
    let mut engine = engine();
    type_letters(&mut engine, "zzzz");
    assert_eq!(engine.preedit().candidates, ["zzzz"]);
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("zzzz".into()));
}

#[test]
fn 两个辅音不冒英文() {
    // `nh` 是全拼简拼（你好），不该拿 `nhs` 来补全；
    // `bj` 在测试小词库里无简拼词，且无元音，不冒英文只留原文
    let mut ime = engine();
    type_letters(&mut ime, "nh");
    assert_eq!(
        ime.preedit().candidates[0],
        "你好",
        "{:?}",
        ime.preedit().candidates
    );
    assert!(!has(&ime, "nhs"), "{:?}", ime.preedit().candidates);

    let mut bj = engine();
    type_letters(&mut bj, "bj");
    assert_eq!(bj.preedit().candidates, ["bj"]);
    assert!(!has(&bj, "bjorn"), "{:?}", bj.preedit().candidates);

    // 有元音/半元音的两个字母照旧给补全（do → do/down…）。
    // 注意 `go` 不算：它是 `gou` 的半截，属于拼音的地盘
    let mut do_ = engine();
    type_letters(&mut do_, "do");
    assert!(
        do_.preedit().candidates.iter().any(|word| word == "do"),
        "{:?}",
        do_.preedit().candidates
    );
}

#[test]
fn 拼音优先_打一半的拼音不冒英文() {
    let mut engine = engine();
    // `sho` 是 `shou` 的半截：这时候在打「手/受」，不该冒出 should 来抢
    type_letters(&mut engine, "sho");
    assert!(!has(&engine, "should"), "{:?}", engine.preedit().candidates);
    // 打完了（shou 是完整音节）也一样
    type_letters(&mut engine, "u");
    assert!(!has(&engine, "should"));
    // 再打一个字母就切不动了：这回轮到英文补全，而且排在中文候选前面
    type_letters(&mut engine, "l");
    assert_eq!(engine.preedit().candidates[0], "should");
    // 打 `nihao` 这种完整拼音更不会掺英文
    engine.set_text("nihao");
    assert!(engine.preedit().candidates.contains(&"你好".to_string()));
}

#[test]
fn 一个字母不掺英文() {
    // 一个字母是拼音"首字母联想"的地盘（n → 你/那/年），英文不插队
    let mut engine = engine();
    type_letters(&mut engine, "h");
    assert!(
        engine
            .preedit()
            .candidates
            .iter()
            .all(|candidate| !candidate.is_ascii()),
        "{:?}",
        engine.preedit().candidates
    );
}

#[test]
fn 大写混合保留在选词框且带英文补全() {
    // 混进大写时不让选词框消失：原文稳居第一位，空格默认上屏原文，
    // 同时给出保留大小写前缀的英文补全供切换选用
    let mut engine = engine();
    type_letters(&mut engine, "he");
    type_letters(&mut engine, "L");
    let cands = engine.preedit().candidates;
    assert_eq!(cands[0], "heL", "原文应保留在选词框第一位：{cands:?}");
    assert!(
        cands.contains(&"heLlo".to_string()),
        "应包含保留大小写前缀的英文补全：{cands:?}"
    );
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("heL".into()));

    // 也可切到英文补全上屏（单页时用 Tab 切换或直接按数字键 2 上屏）
    type_letters(&mut engine, "heL");
    engine.on_key(key(KEY_TAB));
    let picked = engine.preedit().current().unwrap().to_string();
    assert!(picked.starts_with("heL") && picked.len() > 3, "{picked}");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit(picked));
}

#[test]
fn 关掉英文候选就只剩原文() {
    let mut engine = engine_with(Settings {
        english: false,
        ..Settings::default()
    });
    type_letters(&mut engine, "hel");
    assert_eq!(engine.preedit().candidates, ["hel"]);
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("hel".into()));
}

#[test]
fn del_不删英文词库词只恢复默认权重() {
    let mut engine = engine();
    // 先选「hello」上屏，让它在 `hel` 下升到第 1 位
    type_letters(&mut engine, "hel");
    assert_eq!(engine.preedit().candidates[0], "help");
    assert_eq!(pick(&mut engine, "hello"), Action::Commit("hello".into()));

    type_letters(&mut engine, "hel");
    assert_eq!(engine.preedit().candidates[0], "hello");
    // 按 Del：不删词库词「hello」，只清掉它的个人调频，立刻退回「help」之后
    let Action::UpdatePreedit(after) = engine.on_key(key(KEY_DELETE)) else {
        panic!("有个人调频的英文词按 Del 应恢复默认权重并刷新候选");
    };
    assert_eq!(after.candidates[0], "help", "{after:?}");
    assert!(after.candidates.contains(&"hello".to_string()), "{after:?}");
    assert!(engine.dict.hidden(dict::ENGLISH_HIDE_KEY).is_empty());

    // 对没有个人调频的词库词「help」按 Del：只给提示，不删也不拉黑
    assert!(matches!(engine.on_key(key(KEY_DELETE)), Action::Notice(_)));
    assert!(has(&engine, "help"));
}

#[test]
fn 用过的英文词排前面() {
    let mut engine = engine();
    type_letters(&mut engine, "hel");
    assert_eq!(engine.preedit().candidates[0], "help");
    // 挑「hello」上屏：它该被记一笔，下次打 hel 就排最前
    assert_eq!(pick(&mut engine, "hello"), Action::Commit("hello".into()));
    type_letters(&mut engine, "hel");
    assert_eq!(engine.preedit().candidates[0], "hello");
}

#[test]
fn 分段上屏_先选前面一段再接着选() {
    // nihaoma：词库里没有「你好吗」，但「你好」匹配了前 5 个字符 ——
    // 选它之后 ma 还留在预编辑里，接着选「吗」
    let mut engine = engine();
    type_letters(&mut engine, "nihaoma");
    let candidates = engine.preedit().candidates.clone();
    assert_eq!(candidates[0], "你好吗", "整句候选排前面：{candidates:?}");
    assert!(candidates.contains(&"你好".to_string()), "{candidates:?}");

    // 挑「你好」：上屏 + 剩下的接着组词
    let Action::CommitAndContinue(text, rest) = pick(&mut engine, "你好") else {
        panic!("该是分段上屏");
    };
    assert_eq!(text, "你好");
    assert_eq!(rest.text, "ma", "剩下的该是 ma");
    assert_eq!(engine.text(), "ma");
    assert!(!engine.preedit().candidates.is_empty(), "剩下的也得有候选");

    // 剩下的接着选：吗
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("吗".into()));
    assert_eq!(engine.text(), "");
}

#[test]
fn 分段可以一直细到单字() {
    // nihaoma：除了一整段「你好」，也该给单字的「你」——
    // 挑它就上屏「你」，剩下的 haoma 接着组
    let mut engine = engine();
    type_letters(&mut engine, "nihaoma");
    let candidates = engine.preedit().candidates.clone();
    assert!(candidates.contains(&"你好".to_string()), "{candidates:?}");
    assert!(candidates.contains(&"你".to_string()), "{candidates:?}");

    let Action::CommitAndContinue(text, rest) = pick(&mut engine, "你") else {
        panic!("该是分段上屏");
    };
    assert_eq!(text, "你");
    assert_eq!(rest.text, "haoma", "剩下的接着组");
    // 剩下的还能继续一个字一个字挑
    assert!(
        rest.candidates.contains(&"好".to_string()),
        "{:?}",
        rest.candidates
    );
}

#[test]
fn 分段要找得到中间那一段的词() {
    // 回归：`nihaomaneng` 里 `ni hao ma ne`、`ni hao man` 都查不到词，
    // 「你好」在再短一档 —— 以前只看最长的两档，结果只剩单字「你」
    let mut engine = engine();
    type_letters(&mut engine, "nihaomaneng");
    let candidates = engine.preedit().candidates.clone();
    assert!(candidates.contains(&"你好".to_string()), "{candidates:?}");
    assert!(candidates.contains(&"你".to_string()), "{candidates:?}");

    // 挑「你好」：上屏两个字符，剩下的接着组
    let Action::CommitAndContinue(text, rest) = pick(&mut engine, "你好") else {
        panic!("该是分段上屏");
    };
    assert_eq!(text, "你好");
    assert_eq!(rest.text, "maneng");
}

#[test]
fn 黑名单不该盖住词库里的词() {
    // 模拟老版本误删留下的黑名单：词库里的「你好」被记了一笔 ——
    // 现在的规则是"词库里的词删不掉"，所以这一笔不该生效
    let mut engine = engine();
    engine.dict.hide("nihao", "你好").unwrap();
    engine.set_text("nihao");
    assert!(
        engine.preedit().candidates.contains(&"你好".to_string()),
        "词库里的词不该被黑名单挡住：{:?}",
        engine.preedit().candidates
    );
}

#[test]
fn 长串输入也能细到第一个字() {
    // 四个音节：整句/整词候选再长，也总得给"第一个字"，不然只能整词整词地选
    let mut engine = engine();
    type_letters(&mut engine, "nihaobuneng");
    let candidates = engine.preedit().candidates.clone();
    assert!(candidates.contains(&"你".to_string()), "{candidates:?}");

    let Action::CommitAndContinue(text, rest) = pick(&mut engine, "你") else {
        panic!("该是分段上屏");
    };
    assert_eq!(text, "你");
    assert_eq!(rest.text, "haobuneng", "后面的原样留着");
}

#[test]
fn 分段拼出来的句子记进词库() {
    let mut engine = engine();
    type_letters(&mut engine, "nihaoma");
    assert!(matches!(
        pick(&mut engine, "你好"),
        Action::CommitAndContinue(..)
    ));
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("吗".into()));

    // 记下来了：键就是他敲的那串
    assert_eq!(engine.dict.phrases("nihaoma", 9), ["你好吗"]);

    // 再敲同一串键，这句直接排第一
    engine.set_text("nihaoma");
    assert_eq!(engine.preedit().candidates[0], "你好吗");
}

#[test]
fn 按_del_删掉自己拼的句子() {
    let mut engine = engine();
    // 先拼出「妮好吗」（挑两段），它会记进 user_phrase 并在下次打 nihaoma 时排第 1
    type_letters(&mut engine, "nihaoma");
    assert!(matches!(
        pick(&mut engine, "妮好"),
        Action::CommitAndContinue(..)
    ));
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("吗".into()));
    assert_eq!(engine.dict.phrases("nihaoma", 9), ["妮好吗"]);

    // 再打一遍：第一条就是用户记住的「妮好吗」，按 Del 彻底删掉
    engine.set_text("nihaoma");
    assert_eq!(engine.preedit().candidates[0], "妮好吗");
    let Action::UpdatePreedit(preedit) = engine.on_key(key(KEY_DELETE)) else {
        panic!("删完该把候选列表贴回来");
    };
    assert_eq!(preedit.text, "nihaoma", "预编辑不受影响");
    assert_eq!(preedit.selected, 0, "选中回到第一个");
    assert!(engine.dict.phrases("nihaoma", 9).is_empty(), "库里该没了");
    assert!(
        !preedit.candidates.contains(&"妮好吗".to_string()),
        "用户自造词删掉之后不该再出现：{:?}",
        preedit.candidates
    );
    assert_eq!(preedit.candidates[0], "你好吗", "默认整句候选应不受影响");
    assert!(
        engine.dict.hidden("nihaoma").is_empty(),
        "不向黑名单写入屏蔽记录"
    );
}

#[test]
fn 组词时_del_绝不转发() {
    // Del 漏给应用的话，终端里会冒出一串 `^[[3~`
    let mut typing = engine();
    type_letters(&mut typing, "qqq"); // 一个候选都没有
    assert!(matches!(typing.on_key(key(KEY_DELETE)), Action::Notice(_)));
    // 没在组词时照旧是应用的键
    let mut idle = engine();
    assert_eq!(idle.on_key(key(KEY_DELETE)), Action::Forward);
}

#[test]
fn 长按重复时_转发过的按下_抬起也要转发() {
    // 回归：按住退格连删（自动重复把同一个 keycode 喂很多次）。
    // 开始的几拍被我们吃掉（删预编辑），删空之后每一拍都转发给应用 ——
    // 这时候抬起**必须**也转发，不然应用以为退格一直按着：
    // X11/XWayland 那边会自己一直重复，表现就是"我松开了，再输入什么都被删掉"
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    let backspace = key(KEY_BACKSPACE);
    let release = KeyInput {
        pressed: false,
        ..backspace
    };

    // 前五拍删预编辑（我们吃掉），后面几拍转发给应用
    for _ in 0..5 {
        assert!(
            matches!(engine.on_key(backspace), Action::UpdatePreedit(_)),
            "预编辑还该在删"
        );
    }
    assert_eq!(engine.text(), "", "五拍之后预编辑该空了");
    assert_eq!(engine.on_key(backspace), Action::Forward, "删空之后转发");
    // 松手：抬起跟着转发
    assert_eq!(engine.on_key(release), Action::Forward);
}

#[test]
fn 吃掉的按键_抬起照旧不转发() {
    // 反面：全程被我们吃掉的键（没转发过按下），抬起也不该漏给应用
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    let backspace = key(KEY_BACKSPACE);
    assert!(matches!(engine.on_key(backspace), Action::UpdatePreedit(_)));
    let release = KeyInput {
        pressed: false,
        ..backspace
    };
    assert_eq!(engine.on_key(release), Action::Swallow);
}

#[test]
fn 按_del_删不掉词库里的词() {
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    let Action::Notice(message) = engine.on_key(key(KEY_DELETE)) else {
        panic!("该回一句提示");
    };
    assert!(message.contains("删不了"), "{message}");
    // 候选一个不少、库里也没记黑名单
    assert_eq!(engine.preedit().candidates[0], "你好");
    assert!(engine.dict.hidden("nihao").is_empty());
}

#[test]
fn 删完的自造句不会再从用户库冒出且不拉黑词库() {
    let mut engine = engine();
    // 关掉整句拼合以纯测 user_phrase 自造句记忆（或用自定义分段）
    type_letters(&mut engine, "nihaoma");
    assert!(matches!(
        pick(&mut engine, "你好"),
        Action::CommitAndContinue(..)
    ));
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("吗".into()));
    assert_eq!(engine.dict.phrases("nihaoma", 9), ["你好吗"]);

    engine.set_text("nihaoma");
    assert_eq!(engine.preedit().candidates[0], "你好吗");
    assert!(matches!(
        engine.on_key(key(KEY_DELETE)),
        Action::UpdatePreedit(_)
    ));
    // 自造句记录已从 user_phrase 彻底删除，同时不往 user_hidden 写黑名单
    assert!(engine.dict.phrases("nihaoma", 9).is_empty());
    assert!(engine.dict.hidden("nihaoma").is_empty());
}

#[test]
fn 没在组词时_del_是应用的键() {
    // 这个时候 Del 归应用（删它自己的字）；组词当中则一律吃掉，见上一个测试
    let mut engine = engine();
    assert_eq!(engine.on_key(key(KEY_DELETE)), Action::Forward);
}

#[test]
fn 只挑一段不记整句() {
    // 只挑了一次（整串命中）没什么好记的：词库里本来就有
    let mut engine = engine();
    type_letters(&mut engine, "nihao");
    assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好".into()));
    assert!(engine.dict.phrases("nihao", 9).is_empty());
}

#[test]
fn 放弃组词就不记了() {
    // 挑了一段之后按 Esc：这段不该被记成"用户拼的句子"
    let mut typed = engine();
    type_letters(&mut typed, "nihaoma");
    assert!(matches!(
        pick(&mut typed, "你好"),
        Action::CommitAndContinue(..)
    ));
    typed.on_key(key(KEY_ESCAPE));
    assert!(typed.dict.phrases("nihaoma", 9).is_empty());

    // 删光也同理
    let mut erased = engine();
    type_letters(&mut erased, "nihaoma");
    assert!(matches!(
        pick(&mut erased, "你好"),
        Action::CommitAndContinue(..)
    ));
    erased.on_key(key(KEY_BACKSPACE));
    erased.on_key(key(KEY_BACKSPACE));
    assert!(erased.dict.phrases("nihaoma", 9).is_empty());
}

#[test]
fn 整句候选_库里的词拼出长句() {
    // nihaoma：词库里没有「你好吗」这个词，靠「你好」+「吗」拼出来
    let mut engine = engine();
    type_letters(&mut engine, "nihaoma");
    assert!(
        engine.preedit().candidates.contains(&"你好吗".to_string()),
        "{:?}",
        engine.preedit().candidates
    );
}

#[test]
fn 小鹤双拼也能整句() {
    // ni=nihc？不：小鹤里 ni 就是 `ni`，hao 是 `hc`，ma 是 `ma`
    let dict = dict::testing::sample_dict();
    let scheme = DoublePinyin::new(Layout::preset("flypy").unwrap(), dict.syllables(), true);
    let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());
    type_letters(&mut engine, "nihcma");
    assert!(
        engine.preedit().candidates.contains(&"你好吗".to_string()),
        "{:?}",
        engine.preedit().candidates
    );
}

#[test]
fn 整句候选可以关掉() {
    let config = Config::parse("[scheme]\nkind = \"full-pinyin\"\nsentence = false\n").unwrap();
    let dict = dict::testing::sample_dict();
    let scheme = config.build_scheme(&dict).unwrap();
    let texts = |scheme: &dyn Scheme| -> Vec<String> {
        scheme
            .candidates(&dict, "nihaoma", 9)
            .into_iter()
            .map(|candidate| candidate.text)
            .collect()
    };
    let got = texts(scheme.as_ref());
    assert!(!got.contains(&"你好吗".to_string()), "{got:?}");

    // 开着的时候有（对照，免得哪天默默失效）
    let config = Config::parse("[scheme]\nkind = \"full-pinyin\"\n").unwrap();
    let scheme = config.build_scheme(&dict).unwrap();
    let got = texts(scheme.as_ref());
    assert!(got.contains(&"你好吗".to_string()), "{got:?}");
}
