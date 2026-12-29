use super::candidates::mix;
use super::*;
use crate::{
    Action, DoublePinyin, FullPinyin, Key, KeyInput, Layout, LeftRightMode, PageKeys, ToggleKeys,
    packs,
};

#[cfg(test)]
mod mix_tests {
    use super::*;

    fn texts(list: &[Candidate]) -> Vec<&str> {
        list.iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn 中英交错英文打头() {
        let english = ["help", "hello", "hell"]
            .map(|w| Candidate::whole(w, "hel").english())
            .to_vec();
        let chinese = ["合理", "荷兰", "喝了"]
            .map(|w| Candidate::whole(w, "hel"))
            .to_vec();
        let out = mix(english, chinese);
        assert_eq!(
            texts(&out),
            ["help", "合理", "hello", "荷兰", "hell", "喝了"]
        );
    }

    #[test]
    fn 一边排空另一边接着排() {
        let english = vec![Candidate::whole("a", "a").english()];
        let chinese = ["一", "二", "三"]
            .map(|w| Candidate::whole(w, "a"))
            .to_vec();
        assert_eq!(texts(&mix(english, chinese)), ["a", "一", "二", "三"]);
        let only = ["一", "二"].map(|w| Candidate::whole(w, "a")).to_vec();
        assert_eq!(texts(&mix(Vec::new(), only)), ["一", "二"]);
    }
}

#[cfg(test)]
mod engine_tests {
    use super::*;
    use crate::key::xkb::{
        BACKSPACE as KEY_BACKSPACE, COMMA as KEY_COMMA, DELETE as KEY_DELETE, DOWN as KEY_DOWN,
        END as KEY_END, EQUAL as KEY_EQUAL, ESCAPE as KEY_ESCAPE, HOME as KEY_HOME,
        ISO_LEFT_TAB as KEY_ISO_LEFT_TAB, LEFT as KEY_LEFT, MINUS as KEY_MINUS,
        PAGE_DOWN as KEY_PAGE_DOWN, PAGE_UP as KEY_PAGE_UP, PERIOD as KEY_PERIOD,
        RETURN as KEY_RETURN, RIGHT as KEY_RIGHT, SPACE as KEY_SPACE, TAB as KEY_TAB, UP as KEY_UP,
    };

    /// 造一个"有输入框、没按修饰键"的按键。
    /// keycode 直接拿 keysym 顶替 —— 测试里只要求"不同的键有不同的 keycode"，
    /// 好把按下和抬起配上对
    fn key(keysym: u32) -> KeyInput {
        KeyInput::from_xkb(keysym, keysym, true, false, false, true)
    }

    /// 小词库 + 全拼方案
    fn engine_with(settings: Settings) -> Engine {
        let dict = dict::testing::sample_dict();
        let scheme = FullPinyin::new(dict.syllables(), true);
        Engine::new(dict, Box::new(scheme), settings)
    }

    fn engine() -> Engine {
        engine_with(Settings::default())
    }

    /// 关掉中文标点的引擎（`engine()` 默认是开着的）
    fn no_punct_engine() -> Engine {
        engine_with(Settings {
            chinese_punctuation: false,
            ..Settings::default()
        })
    }

    /// 造一个 Ctrl+空格（中英文切换键）
    fn ctrl_space() -> KeyInput {
        KeyInput {
            key: Key::SPACE,
            ctrl: true,
            shortcut: true,
            ..key(KEY_SPACE)
        }
    }

    /// 动作里的预编辑串（不是这个动作就 None）
    fn text_of(action: Action) -> Option<String> {
        match action {
            Action::UpdatePreedit(preedit) => Some(preedit.text),
            _ => None,
        }
    }

    /// 敲一串字母，返回每一步的预编辑串
    fn type_letters(engine: &mut Engine, letters: &str) -> Vec<String> {
        let mut seen = Vec::new();
        for ch in letters.chars() {
            let Some(text) = text_of(engine.on_key(key(ch as u32))) else {
                panic!("打字不该产生别的动作");
            };
            seen.push(text);
        }
        seen
    }

    #[test]
    fn 打_nihao_再空格出你好() {
        let mut engine = engine();
        assert_eq!(type_letters(&mut engine, "nihao").last().unwrap(), "nihao");
        assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好".into()));
        assert_eq!(engine.text(), "");
    }

    #[test]
    fn 预编辑串逐字母长大() {
        let mut engine = engine();
        assert_eq!(
            type_letters(&mut engine, "nihao"),
            ["n", "ni", "nih", "niha", "nihao"]
        );
    }

    #[test]
    fn 打到一半就有候选了() {
        let mut engine = engine();
        type_letters(&mut engine, "ni");
        // ni 的候选就是 你/尼/泥…
        let preedit = engine.preedit();
        assert_eq!(preedit.candidates[0], "你");
        assert!(preedit.candidates.contains(&"泥".to_string()));
        // 再打两个字母，「你好」才出现
        type_letters(&mut engine, "ha");
        assert!(
            engine.preedit().candidates.contains(&"你好".to_string()),
            "打到 niha 时该已经能看见 你好 了：{:?}",
            engine.preedit().candidates
        );
    }

    #[test]
    fn 候选框跟着输入长大() {
        let mut engine = engine();
        type_letters(&mut engine, "nihao");
        let preedit = engine.preedit();
        assert_eq!(preedit.text, "nihao");
        assert_eq!(preedit.candidates[0], "你好");
        assert_eq!(preedit.selected, 0);
        assert_eq!(preedit.current(), Some("你好"));
    }

    // ---- 英文候选（打英文单词时的补全）-----------------------------------------

    /// 现在这一页候选里有没有这个词
    fn has(engine: &Engine, text: &str) -> bool {
        engine.preedit().candidates.iter().any(|c| c == text)
    }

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

    /// 在候选里挑某个词（按下它对应的数字键）
    fn pick(engine: &mut Engine, text: &str) -> Action {
        let index = engine
            .preedit()
            .candidates
            .iter()
            .position(|candidate| candidate == text)
            .unwrap_or_else(|| panic!("候选里没有 {text:?}：{:?}", engine.preedit().candidates));
        engine.on_key(key(0x31 + index as u32))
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
        let dict = dict::testing::sample_dict_with(&[
            ("hou", "后", 1_443_420),
            ("shi hou", "时候", 150_054),
        ]);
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
}
