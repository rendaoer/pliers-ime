use super::candidates::mix;
#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::key::xkb::{
    BACKSPACE as KEY_BACKSPACE, COMMA as KEY_COMMA, DELETE as KEY_DELETE, DOWN as KEY_DOWN,
    END as KEY_END, EQUAL as KEY_EQUAL, ESCAPE as KEY_ESCAPE, HOME as KEY_HOME,
    ISO_LEFT_TAB as KEY_ISO_LEFT_TAB, KP_1 as KEY_KP_1, KP_ENTER as KEY_KP_ENTER, LEFT as KEY_LEFT,
    MINUS as KEY_MINUS, PAGE_DOWN as KEY_PAGE_DOWN, PAGE_UP as KEY_PAGE_UP, PERIOD as KEY_PERIOD,
    RETURN as KEY_RETURN, RIGHT as KEY_RIGHT, SHIFT_L as KEY_SHIFT_L, SPACE as KEY_SPACE,
    TAB as KEY_TAB, UP as KEY_UP,
};
#[allow(unused_imports)]
use crate::{
    Action, DoublePinyin, FullPinyin, Key, KeyInput, Layout, LeftRightMode, PageKeys, ToggleKeys,
    packs,
};

mod advanced_features;
mod english_and_segments;
mod learning_and_emoji;
mod mode_and_punctuation;
mod navigation_and_keys;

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

/// 好把按下和抬起配上对
pub(super) fn key(keysym: u32) -> KeyInput {
    KeyInput::from_xkb(keysym, keysym, true, false, false, true)
}

/// 小词库 + 全拼方案
pub(super) fn engine_with(settings: Settings) -> Engine {
    let dict = dict::testing::sample_dict();
    let scheme = FullPinyin::new(dict.syllables(), true);
    Engine::new(dict, Box::new(scheme), settings)
}

pub(super) fn engine() -> Engine {
    engine_with(Settings::default())
}

/// 关掉中文标点的引擎（`engine()` 默认是开着的）
pub(super) fn no_punct_engine() -> Engine {
    engine_with(Settings {
        chinese_punctuation: false,
        ..Settings::default()
    })
}

/// 造一个 Ctrl+空格（中英文切换键）
pub(super) fn ctrl_space() -> KeyInput {
    KeyInput {
        key: Key::SPACE,
        ctrl: true,
        shortcut: true,
        ..key(KEY_SPACE)
    }
}

/// 动作里的预编辑串（不是这个动作就 None）
pub(super) fn text_of(action: Action) -> Option<String> {
    match action {
        Action::UpdatePreedit(preedit) => Some(preedit.text),
        _ => None,
    }
}

/// 敲一串字母，返回每一步的预编辑串
pub(super) fn type_letters(engine: &mut Engine, letters: &str) -> Vec<String> {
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

/// 现在这一页候选里有没有这个词
pub(super) fn has(engine: &Engine, text: &str) -> bool {
    engine.preedit().candidates.iter().any(|c| c == text)
}

/// 在候选里挑某个词（按下它对应的数字键）
pub(super) fn pick(engine: &mut Engine, text: &str) -> Action {
    let index = engine
        .preedit()
        .candidates
        .iter()
        .position(|candidate| candidate == text)
        .unwrap_or_else(|| panic!("候选里没有 {text:?}：{:?}", engine.preedit().candidates));
    engine.on_key(key(0x31 + index as u32))
}
