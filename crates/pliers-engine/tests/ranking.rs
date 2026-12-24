//! 排序回归测试：拿**真实词库**跑一批「第一名必须是它」的用例。
//!
//! 词库是几十 MB 的派生物、不进仓库，所以默认跳过；想跑就指一份词库副本：
//!
//! ```text
//! PLIERS_RANKING_DICT=/path/to/pinyin.db cargo test -p pliers-engine --test ranking --release
//! ```
//!
//! 用副本（别直接指正在用的词库：输入法开着会独占它）。用户数据走临时文件，
//! 不会碰你自己的调频记录。改排序（词频、整句、调频）之前先跑一遍，改完再跑一遍。

use pliers_engine::{Action, Config, Engine, KeyInput};

/// (输入, 空格上屏该是什么)。往里加用例就是在给排序上保险
const FIRST_CHOICE: &[(&str, &str)] = &[
    ("nihao", "你好"),
    ("shijian", "时间"),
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
    // 精确整句应优先于冷门补全词（yigexin 不该被补全的 yi ge xing「以个性」压过）
    ("yigexin", "一个新"),
    // 静态二元语言模型消歧（冷启动无个人 bigram 时也应选出自然搭配）
    ("wozailai", "我再来"),
    ("gaizhege", "改这个"),
    ("manmandi", "慢慢地"),
    ("zuodehenhao", "做得很好"),
    ("bangwogai", "帮我改"),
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
];

/// 简拼前 5 候选必须包含这些高频词
const TOP5_CONTAINS: &[(&str, &str)] = &[("srf", "输入法")];

/// 这些「拼错字的整句」不许出现在候选里（词被拆成高频单字凑出来的噪音）
const NEVER_LISTED: &[(&str, &str)] = &[
    ("jintiantianqihenhao", "今天天其很好"),
    ("zhegeshurufahaohaoyon", "这个输入法好好哟年"),
];

fn press(engine: &mut Engine, keysym: u32) -> Action {
    engine.on_key(KeyInput {
        keycode: 0,
        keysym,
        pressed: true,
        shortcut: false,
        ctrl: false,
        active: true,
    })
}

/// 敲完 `input` 再按空格，看上屏的是什么
fn typed(engine: &mut Engine, input: &str) -> String {
    for ch in input.chars() {
        press(engine, ch as u32);
    }
    match press(engine, pliers_engine::KEY_SPACE) {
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
    let user = std::env::temp_dir().join(format!("pliers-ranking-{}.db", std::process::id()));
    let config = Config::parse(&format!(
        "[scheme]\nkind = \"full-pinyin\"\n[english]\nenabled = false\n\
         [dict]\npath = {:?}\nuser_path = {:?}\n",
        dict.to_string_lossy(),
        user.to_string_lossy()
    ))
    .unwrap();

    let mut wrong = Vec::new();
    for (input, expected) in FIRST_CHOICE {
        // 每个用例一个新引擎：上一条的选词不会带到下一条
        let mut engine = Engine::from_config(&config).unwrap();
        let got = typed(&mut engine, input);
        if got != *expected {
            wrong.push(format!("{input}: 期望「{expected}」，实际「{got}」"));
        }
    }
    for (input, noise) in NEVER_LISTED {
        let mut engine = Engine::from_config(&config).unwrap();
        let mut last = None;
        for ch in input.chars() {
            last = Some(press(&mut engine, ch as u32));
        }
        if let Some(Action::UpdatePreedit(preedit)) = last {
            if preedit.candidates.iter().any(|c| c == noise) {
                wrong.push(format!("{input}: 候选里不该有「{noise}」"));
            }
        }
    }
    for (input, want) in TOP5_CONTAINS {
        let mut engine = Engine::from_config(&config).unwrap();
        let mut last = None;
        for ch in input.chars() {
            last = Some(press(&mut engine, ch as u32));
        }
        if let Some(Action::UpdatePreedit(preedit)) = last {
            if !preedit.candidates.iter().any(|c| c == want) {
                wrong.push(format!(
                    "{input}: 前 5 候选应包含「{want}」，实际 {:?}",
                    preedit.candidates
                ));
            }
        }
    }
    let flypy_config = Config::parse(&format!(
        "[scheme]\nkind = \"double-pinyin\"\nlayout = \"flypy\"\n[english]\nenabled = false\n\
         [dict]\npath = {:?}\nuser_path = {:?}\n",
        dict.to_string_lossy(),
        user.to_string_lossy()
    ))
    .unwrap();
    for (input, expected) in FLYPY_FIRST_CHOICE {
        let mut engine = Engine::from_config(&flypy_config).unwrap();
        let got = typed(&mut engine, input);
        if got != *expected {
            wrong.push(format!("[flypy] {input}: 期望「{expected}」，实际「{got}」"));
        }
    }
    let _ = std::fs::remove_file(&user);
    assert!(wrong.is_empty(), "排序退步了：\n{}", wrong.join("\n"));
}
