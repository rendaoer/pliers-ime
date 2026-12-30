//! 排序回归测试：拿**真实词库**跑一批「第一名必须是它」的用例。
//!
//! 通过环境变量指定一份已构建完成的万象词库，测试会自动创建临时副本。
//!
//! ```text
//! with-env { PLIERS_RANKING_DICT: "/path/to/pinyin.db" } { cargo test -p pliers-engine --test ranking --release }
//! ```
//!
//! 词库与用户数据都使用临时文件，
//! 不会碰你自己的调频记录。改排序（词频、整句、调频）之前先跑一遍，改完再跑一遍。

use pliers_engine::{
    Action, Dict, DoublePinyin, Engine, FullPinyin, Key, KeyInput, Layout, Settings,
};

/// (输入, 空格上屏该是什么)。往里加用例就是在给排序上保险
const FIRST_CHOICE: &[(&str, &str)] = &[
    ("nihao", "你好"),
    ("shijian", "时间"),
    ("shihou", "时候"),
    ("shiqing", "事情"),
    ("shijie", "世界"),
    ("zhongguo", "中国"),
    ("women", "我们"),
    ("xianzai", "现在"),
    ("yinggai", "应该"),
    ("keyi", "可以"),
    ("dajia", "大家"),
    ("zenme", "怎么"),
    ("shenme", "什么"),
    ("haishi", "还是"),
    ("yijing", "已经"),
    ("dianhua", "电话"),
    ("bukeyi", "不可以"),
    ("ta", "他"),
    ("shi", "是"),
    ("zhe", "这"),
    // 整句
    ("woxiangqu", "我想去"),
    ("wozhidaole", "我知道了"),
    ("jintiantianqihenhao", "今天天气很好"),
    // 高频自然整句应压过权重极低的冷门词库词（shi ma 下「事妈」权重仅 52）
    ("shima", "是吗"),
    // 精确整句应优先于冷门补全词（yigexin 不该被补全的 yi ge xing「以个性」压过）
    ("yigexin", "一个新"),
    // 静态二元语言模型消歧（冷启动无个人 bigram 时也应选出自然搭配）
    ("wozailai", "我再来"),
    ("gaizhege", "改这个"),
    ("manmandi", "慢慢地"),
    ("zuodehenhao", "做得很好"),
    ("bangwogai", "帮我改"),
    ("womengaizenmejiejue", "我们该怎么解决"),
    ("womengaidaima", "我们改代码"),
    ("woshoudaolenidexiaoxi", "我收到了你的消息"),
    ("woxiangzaichongshiyixia", "我想再重试一下"),
    ("shibaihouzidongchongshi", "失败后自动重试"),
    ("gaidehenshunshou", "改得很顺手"),
    ("xiangdehenzhoudao", "想得很周到"),
    ("womenshixianzhidingyigefangan", "我们事先制定一个方案"),
    ("qingfanyingyixiazhegewenti", "请反映一下这个问题"),
    ("zhegecikuhaitinghaoyongde", "这个词库还挺好用的"),
    ("kaixindixiaole", "开心地笑了"),
    // 全拼撇号隔音
    ("xi'an", "西安"),
    ("fang'an", "方案"),
    // 全拼简拼
    ("wsm", "为什么"),
    ("bzd", "不知道"),
    ("zmy", "怎么样"),
    ("cxy", "程序员"),
    ("jjfa", "解决方案"),
    // 半截句尾补全避免误切罕见感叹音节（yo + n）
    ("zhegeshurufahaohaoyon", "这个输入法好好用"),
];

/// 小鹤双拼第一名回归用例（确保双拼同样享受到静态二元消歧与整句优化）
const FLYPY_FIRST_CHOICE: &[(&str, &str)] = &[
    ("wozdld", "我再来"),
    ("gdvege", "改这个"),
    ("mjmjdi", "慢慢地"),
    ("zodehfhc", "做得很好"),
    ("bhwogd", "帮我改"),
    ("woxlquiifj", "我想去吃饭"),
    ("jbtmtmqihfhc", "今天天气很好"),
    ("uima", "是吗"),
    ("uihz", "时候"),
    ("uijm", "时间"),
    ("uiqk", "事情"),
];

/// 简拼前 5 候选必须包含这些高频词
const TOP5_CONTAINS: &[(&str, &str)] = &[("srf", "输入法")];

/// 这些「拼错字的整句」不许出现在候选里（词被拆成高频单字凑出来的噪音）
const NEVER_LISTED: &[(&str, &str)] = &[
    ("jintiantianqihenhao", "今天天其很好"),
    ("zhegeshurufahaohaoyon", "这个输入法好好哟年"),
];

fn press(engine: &mut Engine, key: Key) -> Action {
    engine.on_key(KeyInput::press(key))
}

/// 敲完 `input` 再按空格，看上屏的是什么
fn typed(engine: &mut Engine, input: &str) -> String {
    for ch in input.chars() {
        press(engine, Key::Char(ch));
    }
    match press(engine, Key::SPACE) {
        Action::Commit(text) => text,
        other => format!("{other:?}"),
    }
}

#[test]
fn 常用词第一名() {
    let Some(dict) = std::env::var_os("PLIERS_RANKING_DICT") else {
        eprintln!("没设 PLIERS_RANKING_DICT，跳过（见文件头说明）");
        return;
    };
    let input = std::path::PathBuf::from(dict);
    let dir = tempfile::tempdir().unwrap();
    let dict = dir.path().join("cn-wanxiang.db");
    std::fs::copy(input, &dict).unwrap();
    // 固定词库、禁用学习，不读取本机配置、分类词包、短语或用户数据库。
    let user = dir.path().join("user.db");
    let polluted_user = dir.path().join("polluted.db");
    let make_engine = |flypy: bool, polluted: bool, pack: bool| {
        let data = if polluted { &polluted_user } else { &user };
        let db = if pack {
            Dict::open_with_packs(None, std::slice::from_ref(&dict), data).unwrap()
        } else {
            Dict::open(&dict, data).unwrap()
        };
        let scheme: Box<dyn pliers_engine::Scheme> = if flypy {
            Box::new(DoublePinyin::new(
                Layout::preset("flypy").unwrap(),
                db.syllables(),
                true,
            ))
        } else {
            Box::new(FullPinyin::new(db.syllables(), true))
        };
        Engine::new(
            db,
            scheme,
            Settings {
                english: false,
                learn: false,
                ..Settings::default()
            },
        )
    };

    let mut wrong = Vec::new();
    for (input, expected) in FIRST_CHOICE {
        // 每个用例一个新引擎：上一条的选词不会带到下一条
        let mut engine = make_engine(false, false, false);
        let got = typed(&mut engine, input);
        if got != *expected {
            wrong.push(format!("{input}: 期望「{expected}」，实际「{got}」"));
        }
    }
    for (input, noise) in NEVER_LISTED {
        let mut engine = make_engine(false, false, false);
        let mut last = None;
        for ch in input.chars() {
            last = Some(press(&mut engine, Key::Char(ch)));
        }
        if let Some(Action::UpdatePreedit(preedit)) = last
            && preedit.candidates.iter().any(|c| c == noise)
        {
            wrong.push(format!("{input}: 候选里不该有「{noise}」"));
        }
    }
    for (input, want) in TOP5_CONTAINS {
        let mut engine = make_engine(false, false, false);
        let mut last = None;
        for ch in input.chars() {
            last = Some(press(&mut engine, Key::Char(ch)));
        }
        let Some(Action::UpdatePreedit(preedit)) = last else {
            wrong.push(format!("{input}: 应有候选「{want}」，实际 {last:?}"));
            continue;
        };
        if !preedit.candidates.iter().take(5).any(|c| c == want) {
            wrong.push(format!(
                "{input}: 前 5 候选应包含「{want}」，实际 {:?}",
                preedit.candidates
            ));
        }
    }
    // 分类词包路径还会合并内置音节表，两种加载方式都应给出相同的首选。
    for (input, expected) in FIRST_CHOICE {
        let got = typed(&mut make_engine(false, false, true), input);
        if got != *expected {
            wrong.push(format!("[pack] {input}: 期望「{expected}」，实际「{got}」"));
        }
    }
    for (input, expected) in FLYPY_FIRST_CHOICE {
        let mut engine = make_engine(true, false, false);
        let got = typed(&mut engine, input);
        if got != *expected {
            wrong.push(format!(
                "[flypy] {input}: 期望「{expected}」，实际「{got}」"
            ));
        }
    }

    // 重度个人单字频 + bigram 污染压力测试：
    // 模拟真实日常打字后（的/是/了/吗/在/不/后 等高频单字各选 25 次，且存在「的→是」「是→后」等高频 bigram），
    // 批量验证常用双字词（无上文 & 上文「的」后）都不会被两个高频单字拆出的非词组合劫持
    {
        let dict_conn = Dict::open(&dict, &polluted_user).unwrap();
        for ch in [
            "的", "是", "了", "吗", "在", "不", "我", "有", "就", "都", "后",
        ] {
            for _ in 0..25 {
                dict_conn.note_used(ch).unwrap();
            }
        }
        for (a, b) in [
            ("的", "是"),
            ("是", "后"),
            ("是", "见"),
            ("是", "请"),
            ("是", "的"),
            ("不", "是"),
            ("就", "是"),
            ("的", "不"),
        ] {
            for _ in 0..10 {
                dict_conn.note_bigram(a, b).unwrap();
            }
        }
    }
    for (input, expected) in [
        ("uihz", "时候"),
        ("uijm", "时间"),
        ("uiqk", "事情"),
        ("uijp", "世界"),
        ("uima", "是吗"),
        ("buui", "不是"),
        ("jqui", "就是"),
        ("dzui", "都是"),
        ("hdui", "还是"),
        ("keyi", "可以"),
        ("womf", "我们"),
        ("ufme", "什么"),
        ("zfme", "怎么"),
        ("xmzd", "现在"),
    ] {
        // 无上文
        let mut engine = make_engine(true, true, false);
        let got = typed(&mut engine, input);
        if got != expected {
            wrong.push(format!(
                "[polluted/flypy] {input}: 期望「{expected}」，实际「{got}」"
            ));
        }
        // 上文为「的」后（如「的时候」「的时间」「的事情」）
        if matches!(input, "uihz" | "uijm" | "uiqk" | "uijp") {
            let mut engine = make_engine(true, true, false);
            let prev = typed(&mut engine, "de");
            assert_eq!(prev, "的");
            let got = typed(&mut engine, input);
            if got != expected {
                wrong.push(format!(
                    "[polluted/flypy after 的] {input}: 期望「{expected}」，实际「{got}」"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "排序退步了：\n{}", wrong.join("\n"));
}
