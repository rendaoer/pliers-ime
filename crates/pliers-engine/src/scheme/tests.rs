use std::collections::BTreeMap;

use super::layout::{NATURAL_FINALS, UNENCODABLE};
use super::*;
use crate::dict::testing::sample_dict;

/// 词库里的 412 个音节（测试里用一份完整的，别依赖真库）
fn syllables() -> Vec<String> {
    crate::pinyin::SYLLABLES
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

#[test]
fn 自然码键位() {
    let layout = Layout::preset("natural").unwrap();
    // 零声母：抄首字母再压韵母
    for (syllable, want) in [
        ("ni", "ni"),
        ("hao", "hk"),
        ("zhang", "vh"),
        ("ang", "ah"),
        ("a", "aa"),
        ("ai", "al"),
        ("en", "ef"),
        ("xi", "xi"),
        ("xian", "xm"),
        ("zhuang", "vd"),
        ("juan", "jr"),
        ("jun", "jp"),
        ("lve", "lt"),
    ] {
        assert_eq!(layout.encode(syllable).as_deref(), Some(want), "{syllable}");
    }
}

#[test]
fn 小鹤和微软的韵母键不一样() {
    // 小鹤：ao→c, ei→w, in→b；微软：ing 在分号上
    let flypy = Layout::preset("flypy").unwrap();
    let mspy = Layout::preset("mspy").unwrap();
    assert_eq!(flypy.encode("hao").as_deref(), Some("hc"));
    assert_eq!(flypy.encode("bei").as_deref(), Some("bw"));
    assert_eq!(flypy.encode("xin").as_deref(), Some("xb"));
    assert_eq!(mspy.encode("xing").as_deref(), Some("x;"));
}

#[test]
fn 每个音节都能编成两键() {
    // 双拼是"两键一音节"，`m`/`n`/`ng`（呣/嗯/唔）这种单键感叹词塞不进这个模型 ——
    // 词表里有，但双拼方案一般打 `en`（恩）。除了它们，别的音节都要能编出来
    for name in ["natural", "flypy", "mspy"] {
        let layout = Layout::preset(name).unwrap();
        for syllable in syllables() {
            if let Some(code) = layout.encode(&syllable) {
                assert_eq!(code.chars().count(), 2, "{syllable} → {code}");
            }
        }
        assert!(
            layout.unencodable(&syllables()).is_empty(),
            "{name} 漏了：{:?}",
            layout.unencodable(&syllables())
        );
    }
}

#[test]
fn 双拼打你好() {
    let double = DoublePinyin::new(Layout::preset("natural").unwrap(), &syllables(), true);
    // 自然码：ni = n+i，hao = h+k
    assert_eq!(double.lookup_codes("nihk"), ["ni hao"]);
    // 小鹤：hao = h+c
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
    assert_eq!(flypy.lookup_codes("nihc"), ["ni hao"]);
}

#[test]
fn 双拼漏打一个键后面照样联想() {
    // 想打 na wo xian zai（flypy: na wo xm zd），但 xian 只打了声母 x、漏了 m：
    // 严格解码里 `xz` 解不出音节，后面整串作废；容错解码把 x 当通配，接着往下解
    let dict = sample_dict();
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
    assert!(
        flypy.decode_pairs("nawoxzd").is_none(),
        "前提：严格解码失败"
    );
    let out: Vec<String> = flypy
        .candidates(&dict, "nawoxzd", 9)
        .into_iter()
        .map(|candidate| candidate.text)
        .collect();
    assert!(out.contains(&"那我现在".to_string()), "{out:?}");
}

#[test]
fn 双拼漏打两个键不乱猜() {
    // 两处都解不出来：容错只容忍一处，不去排列组合
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
    assert!(flypy.decode_lenient("xzxz").is_none());
}

#[test]
fn 双拼半截最后音节也拼整句() {
    // 用户报的：`nawoxmz`（小鹤）只给「那我先」，
    // 最后那个 `z` 还没打 `d` 的时候也要能拼出「那我现在」
    let dict = sample_dict();
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
    let out: Vec<String> = flypy
        .candidates(&dict, "nawoxmz", 9)
        .into_iter()
        .map(|candidate| candidate.text)
        .collect();
    assert_eq!(out.first().map(String::as_str), Some("那我现在"), "{out:?}");
}

#[test]
fn 全拼半截最后音节也拼整句() {
    // 全拼同理：`nawoxianz` 的 `z` 补成 zai 之后能拼出「那我现在」
    let dict = sample_dict();
    let full = FullPinyin::new(&syllables(), true);
    let out: Vec<String> = full
        .candidates(&dict, "nawoxianz", 9)
        .into_iter()
        .map(|candidate| candidate.text)
        .collect();
    assert_eq!(out.first().map(String::as_str), Some("那我现在"), "{out:?}");
}

#[test]
fn 全拼分得清拼音和英文() {
    let full = FullPinyin::new(&syllables(), true);
    // 在打中文：切得完（nihao）或者还挂在某个音节上（sho、zho、sh）
    for input in ["nihao", "shou", "sho", "sh", "zho", "ni", "xian", "n"] {
        assert!(full.looks_pinyin(input), "{input} 该算在打中文");
    }
    // 在打英文：切不动，也不是任何音节的半截
    for input in ["hello", "hel", "config", "the", "struct", "nih"] {
        assert!(!full.looks_pinyin(input), "{input} 该算在打英文");
    }
}

#[test]
fn 双拼和码表也分得清() {
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
    // 两键一组解完了 = 在打中文；前面解完且末尾奇数键为合法声母首键（nih / wom / key）同样在打中文，
    // 避免双拼敲到奇数键时英文补全突然闪跳抢首位
    assert!(flypy.looks_pinyin("nihc"), "你好");
    assert!(flypy.looks_pinyin("nih"), "你好敲到第 3 键，仍在打中文");
    assert!(
        flypy.looks_pinyin("wom"),
        "我们敲到第 3 键，不该被 woman 抢位"
    );
    assert!(
        flypy.looks_pinyin("key"),
        "可以敲到第 3 键，不该被 key 抢位"
    );
    assert!(!flypy.looks_pinyin("hello"), "解不出来的键 → 打英文");
    assert!(!flypy.looks_pinyin("rust"), "解不出来的键 → 打英文");
    assert!(!flypy.looks_pinyin("ok"), "非法两键对 → 打英文");
    // 码表：敲什么都是码，不掺英文
    assert!(CodeTable::new("wubi").looks_pinyin("hello"));
}

#[test]
fn 双拼支持模糊音_颠倒纠错与编码分隔提示() {
    let dict = sample_dict();
    // 1. 模糊音：zh=z，小鹤里 `zhong`=`vs`、`zong`=`zs`
    let fuzzy = FuzzyRules::parse(&["zh=z".to_string()]).unwrap();
    let flypy_fuzzy =
        DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true).with_fuzzy(fuzzy);
    let codes = flypy_fuzzy.lookup_codes("vs");
    assert!(codes.contains(&"zhong".to_string()), "{codes:?}");
    assert!(codes.contains(&"zong".to_string()), "{codes:?}");

    // 2. 相邻键颠倒纠错：小鹤 `bung`（不能）前两键敲反成 `ubng`（`ub` 为非法小鹤音节）
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
    assert!(flypy.decode_pairs("ubng").is_none());
    let out: Vec<String> = flypy
        .candidates(&dict, "ubng", 9)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert!(
        out.contains(&"不能".to_string()),
        "ubng 应纠错出不能：{out:?}"
    );

    // 关闭 typo_correct 后不再纠错
    let no_corr = flypy.with_typo_correct(false);
    let out_off: Vec<String> = no_corr
        .candidates(&dict, "ubng", 9)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert!(
        !out_off.contains(&"不能".to_string()),
        "关闭纠错后不应给出不能：{out_off:?}"
    );

    // 3. 预编辑两键分组 + 光标位置映射 + 全拼提示
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
    assert_eq!(flypy.format_preedit("ni", 2), None);
    assert_eq!(
        flypy.format_preedit("nihcma", 4),
        Some(("ni hc ma".to_string(), 5))
    );
    assert_eq!(
        flypy.format_preedit("nihcma", 6),
        Some(("ni hc ma".to_string(), 8))
    );
    assert_eq!(flypy.pinyin_hint("nihc").as_deref(), Some("ni hao"));
    assert_eq!(flypy.pinyin_hint("ni"), None);
}

#[test]
fn 双拼长输入的分段前缀到单音节() {
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
    let codes = flypy.prefix_codes("wouiyigextug");
    assert!(!codes.is_empty(), "分段前缀不该是空的");
    assert_eq!(
        codes.last().unwrap().1,
        2,
        "最短的该是两键一个音节：{codes:?}"
    );
    assert!(codes[0].1 > codes.last().unwrap().1, "{codes:?}");
}

#[test]
fn 零声母音节的全拼也认() {
    // 小鹤自家的规则是「安 = aj」，但大家都习惯按全拼打 —— 两种都得认
    let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
    // 小鹤自家的码：安 = a+(an→j) = `aj`，爱 = a+(ai→d) = `ad`；
    // 全拼的 `an` / `ai` 现在也认（欧/恩/儿本来就是全拼，重复插入会被跳过）
    for (code, want) in [
        ("aj", "an"),
        ("an", "an"),
        ("ad", "ai"),
        ("ai", "ai"),
        ("ou", "ou"),
        ("en", "en"),
        ("er", "er"),
    ] {
        assert_eq!(
            flypy.decode_syllable(code),
            Some(want),
            "{code} 该解成 {want}"
        );
    }
    // 声母+韵母的老码一个都不能坏
    assert_eq!(flypy.decode_syllable("ni"), Some("ni"));
    assert_eq!(flypy.decode_syllable("hc"), Some("hao"));
    assert_eq!(flypy.decode_syllable("bung"), None, "这是四键，不是一组");
}

#[test]
fn 每个音节的码都解回自己() {
    // 撞车的后果是"某个音节永远打不出来"：`ng` 这个码被「嗯」占了之后，
    // 小鹤用户打 bung 就再也出不来「不能」
    for name in ["natural", "flypy", "mspy"] {
        let layout = Layout::preset(name).unwrap();
        let double = DoublePinyin::new(layout.clone(), &syllables(), true);
        for syllable in syllables() {
            if UNENCODABLE.contains(&syllable.as_str()) {
                continue; // 感叹词双拼打不出来（嗯 打 en），不算
            }
            let code = layout.encode(&syllable).unwrap();
            assert_eq!(
                double.decode_syllable(&code),
                Some(syllable.as_str()),
                "{name}：码 {code:?} 解出来不是 {syllable}"
            );
        }
    }
}

#[test]
fn 双拼能打出不能() {
    // 用户报的那个 bug：小鹤 bung = bu + neng = 不能
    let layout = Layout::preset("flypy").unwrap();
    let double = DoublePinyin::new(layout, &syllables(), true);
    assert_eq!(double.lookup_codes("bung"), ["bu neng"]);
    // 自然码和微软的 neng 也在 g 上
    for name in ["natural", "mspy"] {
        let double = DoublePinyin::new(Layout::preset(name).unwrap(), &syllables(), true);
        assert_eq!(double.lookup_codes("bung"), ["bu neng"], "{name}");
    }
}

#[test]
fn 双拼的半截音节也补全() {
    let double = DoublePinyin::new(Layout::preset("natural").unwrap(), &syllables(), true);
    // 只打了 h：所有 h 开头的音节都该试一遍，包括 hao
    let codes = double.lookup_codes("nih");
    assert!(codes.contains(&"ni hao".to_string()), "{codes:?}");
}

#[test]
fn 自定义键位能在预设上改() {
    // 就用自然码，但把 ao 从 k 挪到 c（小鹤的位置）
    let keys: BTreeMap<String, String> =
        [("ao".to_string(), "c".to_string())].into_iter().collect();
    let layout = Layout::preset("natural").unwrap().with_keys(&keys).unwrap();
    assert_eq!(layout.encode("hao").as_deref(), Some("hc"));
    // 没动过的键还按预设来
    assert_eq!(layout.encode("ni").as_deref(), Some("ni"));
    assert_eq!(layout.encode("zhang").as_deref(), Some("vh"));
}

#[test]
fn 键位表可以从零写() {
    // layout = "none" + 自己填一套：这里只填几个，验证写法通了
    let keys: BTreeMap<String, String> = [("zh", "u"), ("ao", "c"), ("ang", "h"), ("an", "j")]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let layout = Layout::empty().with_keys(&keys).unwrap();
    assert_eq!(layout.encode("zhang").as_deref(), Some("uh"));
    assert_eq!(layout.encode("hao").as_deref(), Some("hc"));
    // 没定义的韵母就编不出来：ai 没写，所以 bai 出不来 —— unencodable 会列出来
    let missing = layout.unencodable(&syllables());
    assert!(missing.contains(&"bai".to_string()), "{missing:?}");
    // 单字母韵母不用定义：ni 就是 n + i
    assert!(!missing.contains(&"ni".to_string()), "{missing:?}");
}

#[test]
fn 键位写错了要报错() {
    // 值不是单个字符
    let keys: BTreeMap<String, String> =
        [("ao".to_string(), "kk".to_string())].into_iter().collect();
    let err = Layout::preset("natural")
        .unwrap()
        .with_keys(&keys)
        .unwrap_err();
    assert!(err.contains("一个字符"), "{err}");

    // 键不是字母
    let keys: BTreeMap<String, String> =
        [("ao".to_string(), "1".to_string())].into_iter().collect();
    assert!(Layout::preset("natural").unwrap().with_keys(&keys).is_err());
}

#[test]
fn 报错要说缺的是哪个韵母() {
    let mut keys: BTreeMap<String, String> = BTreeMap::new();
    for (finals, key) in NATURAL_FINALS {
        keys.insert((*finals).to_string(), key.to_string());
    }
    keys.remove("ang");
    keys.remove("ai");
    let layout = Layout::empty().with_keys(&keys).unwrap();
    assert_eq!(layout.missing_finals(&syllables()), ["ai", "ang"]);
}

#[test]
fn 音节表里的脏数据不会被当成缺韵母() {
    // rime 词库里 `均订` 的码写成了 `junding`（本该是 `jun ding`），
    // 这个词库会把 `junding` 当成一个"音节"塞进音节表。
    // 去掉声母会算出 `unding` —— 那不是韵母，不能报给用户
    let mut keys: BTreeMap<String, String> = BTreeMap::new();
    for (finals, key) in NATURAL_FINALS {
        keys.insert((*finals).to_string(), key.to_string());
    }
    let layout = Layout::empty().with_keys(&keys).unwrap();
    assert!(
        layout.missing_finals(&["junding".to_string()]).is_empty(),
        "脏音节不该报成缺韵母"
    );
    // 真实存在但没配键位的韵母照样要报
    keys.remove("ang");
    let layout = Layout::empty().with_keys(&keys).unwrap();
    let mut words = syllables();
    words.push("junding".to_string());
    assert_eq!(layout.missing_finals(&words), ["ang"]);
}

#[test]
fn 漏写韵母会被查出来() {
    // 故意把自然码的 ang 删掉（拿一个不存在的键名去覆盖不会删掉原来的，
    // 这里直接用空表 + 少一个韵母的写法）
    let mut keys: BTreeMap<String, String> = BTreeMap::new();
    for (finals, key) in NATURAL_FINALS {
        keys.insert((*finals).to_string(), key.to_string());
    }
    keys.remove("ang");
    let layout = Layout::empty().with_keys(&keys).unwrap();
    let missing = layout.unencodable(&syllables());
    assert!(missing.contains(&"ang".to_string()), "{missing:?}");
    assert!(missing.contains(&"zhang".to_string()), "{missing:?}");
    // 感叹词不算"漏"（双拼本来就没法打）
    assert!(!missing.contains(&"ng".to_string()));
}

#[test]
fn 微软双拼收分号() {
    let mspy = DoublePinyin::new(Layout::preset("mspy").unwrap(), &syllables(), true);
    assert!(mspy.accepts(';'));
    assert!(mspy.accepts('z'));
    let natural = DoublePinyin::new(Layout::preset("natural").unwrap(), &syllables(), true);
    assert!(!natural.accepts(';'));
}

#[test]
fn 全拼模糊音双向互通() {
    let dict = sample_dict();
    let rules = FuzzyRules::parse(&["sh=s".into(), "in=ing".into()]).unwrap();
    let fuzzy = FullPinyin::new(&syllables(), true).with_fuzzy(rules);
    // sample_dict 里有 shi jian -> 时间；打 sijian 也能通过 sh=s 命中「时间」
    let out: Vec<String> = fuzzy
        .candidates(&dict, "sijian", 9)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert!(out.contains(&"时间".to_string()), "{out:?}");
}

#[test]
fn 自定义内存码表支持自定义字符集与前缀开关() {
    let dict = sample_dict();
    let table = CodeTable::with_options(
        "latex",
        TableOptions {
            label: Some("LaTeX".into()),
            alphabet: Some("abcdefghijklmnopqrstuvwxyz\\".into()),
            prefix_match: true,
            max_code_len: Some(4),
            auto_commit: true,
            allow_english: false,
            memory_entries: vec![
                ("\\alp".into(), "α".into(), 100),
                ("\\bet".into(), "β".into(), 100),
            ],
        },
    );
    assert!(table.accepts('\\'));
    assert_eq!(table.auto_commit_len(), Some(4));
    let out: Vec<String> = table
        .candidates(&dict, "\\al", 5)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert_eq!(out, vec!["α"]);
}

#[test]
fn 全拼拼写纠错支持常见误拼与相邻换位() {
    let dict = sample_dict();
    let pinyin = FullPinyin::new(&syllables(), true);

    // 相邻字母颠倒：nihoa → nihao → 你好
    let out: Vec<String> = pinyin
        .candidates(&dict, "nihoa", 9)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert_eq!(out.first().map(String::as_str), Some("你好"), "{out:?}");

    // 整句中的相邻颠倒：nihoama → nihaoma → 你好吗
    let sent: Vec<String> = pinyin
        .candidates(&dict, "nihoama", 9)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert!(sent.contains(&"你好吗".to_string()), "{sent:?}");

    // gn/mg 尾音误拼：shijain → shijian → 时间，buneign/zhogn
    let time: Vec<String> = pinyin
        .candidates(&dict, "shijain", 9)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert!(time.contains(&"时间".to_string()), "{time:?}");

    let neng_gn: Vec<String> = pinyin
        .candidates(&dict, "bunegn", 9)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert!(neng_gn.contains(&"不能".to_string()), "{neng_gn:?}");

    let neng_mg: Vec<String> = pinyin
        .candidates(&dict, "bunemg", 9)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert!(neng_mg.contains(&"不能".to_string()), "{neng_mg:?}");

    // 关闭 typo_correct 后不再纠错
    let strict = FullPinyin::new(&syllables(), true).with_typo_correct(false);
    let strict_out: Vec<String> = strict
        .candidates(&dict, "nihoa", 9)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert!(!strict_out.contains(&"你好".to_string()), "{strict_out:?}");
}

#[test]
fn 罕见感叹音节不会截断句尾补全且保留显式隔音() {
    let dict = crate::dict::testing::sample_dict_with(&[
        ("yo", "哟", 5000),
        ("n", "嗯", 1_000_000),
        ("yong", "用", 500_000),
    ]);
    let scheme = FullPinyin::new(dict.syllables(), true);
    assert_eq!(scheme.candidates(&dict, "haoyon", 5)[0].text, "好用");
    assert_eq!(scheme.candidates(&dict, "haoyo'n", 5)[0].text, "好哟嗯");
}
