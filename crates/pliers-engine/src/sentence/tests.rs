use super::*;
use crate::dict::testing::sample_dict;

fn syllables(input: &[&str]) -> Vec<String> {
    input.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn 库里没有整词也能拼出句子() {
    // 「你好吗」不在词库里：你好 + 吗 拼出来
    let dict = sample_dict();
    let out = candidates(&dict, "pinyin", &syllables(&["ni", "hao", "ma"]), 3);
    assert_eq!(out[0], "你好吗", "{out:?}");
}

#[test]
fn 优先用长词而不是一个字一个字() {
    // shi + jian：单字「是」「见」的权重加起来比「时间」高，
    // 靠长词奖励才能选对
    let dict = sample_dict();
    let out = candidates(&dict, "pinyin", &syllables(&["shi", "jian"]), 3);
    assert_eq!(out[0], "时间", "{out:?}");
}

#[test]
fn 一元词频模型分不清你号码和你好吗() {
    // 诚实记一笔：`nihaoma` 的两个切法「你好|吗」和「你|号码」在词频模型里
    // 是同一档次（都是 2 个词、3 个字），谁在前面全看库里那两个词的权重谁高，
    // 所以词库里没有整词时可能先给一个不太对的切法。用户选过一次「你好」之后
    // （user_word 加权重），「你好吗」就会翻上来 —— 见 engine 的测试
    let dict = sample_dict();
    let out = candidates(&dict, "pinyin", &syllables(&["ni", "hao", "ma"]), 3);
    assert!(out.contains(&"你好吗".to_string()), "{out:?}");
}

#[test]
fn 两字词加单字也能拼() {
    let dict = sample_dict();
    let out = candidates(&dict, "pinyin", &syllables(&["ni", "hao", "bu"]), 3);
    assert_eq!(out[0], "你好不", "{out:?}");
}

#[test]
fn 一个音节不拼句() {
    let dict = sample_dict();
    assert!(candidates(&dict, "pinyin", &syllables(&["ni"]), 3).is_empty());
}

#[test]
fn 查不到的读音就拼不出来() {
    let dict = sample_dict();
    // 词库里没有任何 qq 相关的词
    assert!(candidates(&dict, "pinyin", &syllables(&["qq", "qq"]), 3).is_empty());
}

#[test]
fn 候选不会重复() {
    let dict = sample_dict();
    let out = candidates(&dict, "pinyin", &syllables(&["ni", "hao"]), 3);
    let mut sorted = out.clone();
    sorted.dedup();
    assert_eq!(sorted, out, "同一个句子不该出现两次：{out:?}");
}

#[test]
fn 半截句尾补全后拼整句() {
    let dict = sample_dict();
    // na wo xian + z：补成 zai 才是「那我现在」，补成 zuo 只是「那我先做」
    let out = candidates_with_tail(
        &dict,
        "pinyin",
        &syllables(&["na", "wo", "xian"]),
        &syllables(&["zuo", "zai"]),
        5,
    );
    assert_eq!(out.first().map(String::as_str), Some("那我现在"), "{out:?}");
    assert!(
        !out.iter().any(|text| text == "那我先做"),
        "差一百多倍的补全不该列出来：{out:?}"
    );
}

#[test]
fn 误选一两次不带偏整句切法() {
    let dict = sample_dict();
    // 用户顺手点过两次「那我先」：单字候选里它该往前挪，
    // 但整句不该因此把「那我现在」挤掉
    dict.note_used("那我先").unwrap();
    dict.note_used("那我先").unwrap();
    let out = candidates_with_tail(
        &dict,
        "pinyin",
        &syllables(&["na", "wo", "xian"]),
        &syllables(&["zai"]),
        5,
    );
    assert_eq!(out.first().map(String::as_str), Some("那我现在"), "{out:?}");

    // 选到第三次，说明是真习惯，整句也跟着调
    dict.note_used("那我先").unwrap();
    let out = candidates_with_tail(
        &dict,
        "pinyin",
        &syllables(&["na", "wo", "xian"]),
        &syllables(&["zai"]),
        5,
    );
    assert_eq!(out.first().map(String::as_str), Some("那我先在"), "{out:?}");
}

#[test]
fn 一个音节加半截也拼句() {
    let dict = sample_dict();
    // 只有一个完整音节时也要能拼：na + 半截 z
    let out = candidates_with_tail(
        &dict,
        "pinyin",
        &syllables(&["na"]),
        &syllables(&["zai", "zuo"]),
        5,
    );
    assert_eq!(out.first().map(String::as_str), Some("那在"), "{out:?}");
}

#[test]
fn 个人bigram让常见搭配胜出() {
    let dict = sample_dict();
    let seq = syllables(&["ni", "hao", "ma"]);
    assert_eq!(candidates(&dict, "pinyin", &seq, 3)[0], "你好吗");
    dict.note_bigram("你", "号码").unwrap();
    dict.note_bigram("你", "号码").unwrap();
    let out = candidates(&dict, "pinyin", &seq, 3);
    assert_eq!(out[0], "你号码", "{out:?}");
}

#[test]
fn 个人bigram能把同音次选词拉进整句() {
    let dict = sample_dict();
    let seq = syllables(&["shi", "hao"]);
    assert_eq!(candidates(&dict, "pinyin", &seq, 3)[0], "是好");
    dict.note_bigram("是", "号").unwrap();
    let out = candidates(&dict, "pinyin", &seq, 3);
    assert_eq!(out[0], "是号", "{out:?}");
}

#[test]
fn 多切分只比较音节数最少的切法() {
    let dict = sample_dict();
    // 2 个音节的 ["ni", "hao"] 不该被更碎的 3 音节切法压过
    let segs = vec![syllables(&["ni", "hao"]), syllables(&["ni", "hao", "ma"])];
    let out = scored_candidates_multi(&dict, "pinyin", &segs, 5);
    assert_eq!(
        out.first().map(|(t, _)| t.as_str()),
        Some("你好"),
        "{out:?}"
    );
}

#[test]
fn 静态二元模型与上文穿透解决同音消歧() {
    let dir = std::env::temp_dir().join(format!("pliers-sent-lm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    crate::dict::testing::keep_dir(dir.clone());
    let path = dir.join("pinyin.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        crate::dict::create_schema(&conn).unwrap();
        // 模拟真实词库里的词频悬殊：在 >> 再，该 >> 改，的 >> 地
        for (code, text, weight) in [
            ("wo", "我", 8_000_000_i64),
            ("zai", "在", 20_000_000),
            ("zai", "再", 2_000_000),
            ("lai", "来", 5_000_000),
            ("gai", "该", 5_000_000),
            ("gai", "改", 1_200_000),
            ("zhe ge", "这个", 3_000_000),
            ("man man", "慢慢", 200_000),
            ("di", "的", 60_000_000),
            ("di", "地", 3_500_000),
        ] {
            conn.execute(
                "INSERT INTO word (scheme, code, text, weight) VALUES ('pinyin', ?1, ?2, ?3)",
                rusqlite::params![code, text, weight],
            )
            .unwrap();
        }
        for syl in crate::pinyin::SYLLABLES.split_whitespace() {
            conn.execute(
                "INSERT INTO syllable (syl) VALUES (?1)",
                rusqlite::params![syl],
            )
            .unwrap();
        }
    }
    let dict = Dict::open(&path, &dir.join("user.db")).unwrap();

    // 1) 冷启动：我再来 压过 我在来
    let out = detailed_candidates(&dict, "pinyin", &syllables(&["wo", "zai", "lai"]), None, 5);
    assert_eq!(out[0].text, "我再来", "{out:?}");
    assert_eq!(out[0].segments, ["我", "再", "来"]);

    // 2) 冷启动 + 上文穿透：帮我 + 改这个 压过 该这个
    let out = detailed_candidates(
        &dict,
        "pinyin",
        &syllables(&["gai", "zhe", "ge"]),
        Some("帮我"),
        5,
    );
    assert_eq!(out[0].text, "改这个", "{out:?}");
    assert_eq!(out[0].segments, ["改", "这个"]);

    // 3) 冷启动：慢慢地 压过 慢慢的
    let out = detailed_candidates(&dict, "pinyin", &syllables(&["man", "man", "di"]), None, 5);
    assert_eq!(out[0].text, "慢慢地", "{out:?}");
}

#[test]
fn 词库合并副词或助词时仍能匹配搭配且解释分与搜索一致() {
    let dict = crate::dict::testing::sample_dict_with(&[
        ("wo xiang zai", "我想在", 1607),
        ("wo xiang zai", "我想再", 1446),
        ("chong shi yi xia", "重试一下", 954),
        ("kai xin", "开心", 49_544),
        ("di", "地", 610_459),
        ("xiao le", "笑了", 15_638),
        ("di xiao le", "低笑了", 2140),
    ]);
    for (code, expected) in [
        ("kai xin di xiao le", "开心地笑了"),
        ("wo xiang zai chong shi yi xia", "我想再重试一下"),
    ] {
        let syllables = code
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>();
        let out = detailed_candidates(&dict, "pinyin", &syllables, None, 5);
        assert_eq!(out[0].text, expected, "{out:?}");
        let explain = explain_segments(&dict, "pinyin", code, &out[0].segments, None).unwrap();
        assert!((explain.total() - out[0].score).abs() < 1e-9);
    }
}
