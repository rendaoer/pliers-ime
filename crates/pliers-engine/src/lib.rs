//! 输入法引擎：只做"这个按键该干什么"的决定，完全不碰 Wayland。
//!
//! 引擎自己不管拼音怎么切、候选怎么排 —— 那些在 `scheme`（输入方案）和
//! `dict`（SQLite 词库）里。引擎只负责**按键的状态机**：
//!
//! ```text
//! 按键 ──► KeyInput ──► Engine ──► Action ──► 协议层照做
//!                        │
//!                        ├── scheme：这串键对应哪些码（全拼切音节 / 双拼解码 / 五笔码）
//!                        ├── dict  ：这些码对应哪些词、谁排前面（词频 + 用户习惯）
//!                        └── english：不像拼音的那串字母，拿去补全英文单词（hel → hello）
//! ```
//!
//! 拆开的好处：换输入方案（全拼↔双拼↔五笔）改配置文件就行；加词、调权重改数据库就行；
//! 都不需要动这个文件。

pub mod calc;
pub mod config;
pub mod custom_scheme;
pub mod dict;
pub mod english;
pub mod fetch;
pub mod key;
mod lm;
pub mod packs;
mod pinyin;
mod scheme;
mod sentence;
pub mod skin;
pub mod snippets;
pub mod symbols;
pub mod zhconv;

pub use config::{Config, EXAMPLE as EXAMPLE_CONFIG, SchemeConfig};
pub use dict::Dict;
pub use english::Words;
pub use key::{Key, KeyInput};
pub use pinyin::SYLLABLES;
pub use scheme::{CodeTable, DoublePinyin, FullPinyin, FuzzyRules, Layout, Scheme, TableOptions};
pub use skin::{PopupLayout, ResolvedSkin, SkinColors, SystemColorScheme};

/// 英文补全和中文候选交错着排：英文第一个打头（这串字母都不像拼音了，
/// 英文最可能是想要的），之后中文、英文轮流 —— `hel` 排成
/// help 合理 hello 荷兰 hell …，而不是五个英文一排、中文全挤在后面。
///
/// 两边各自的内部顺序不变；一边排空了，另一边接着往下排
fn mix(english: Vec<Candidate>, chinese: Vec<Candidate>) -> Vec<Candidate> {
    let mut out = Vec::with_capacity(english.len() + chinese.len());
    let mut english = english.into_iter();
    let mut chinese = chinese.into_iter();
    out.extend(english.next());
    loop {
        let c = chinese.next();
        let e = english.next();
        if c.is_none() && e.is_none() {
            break;
        }
        out.extend(c);
        out.extend(e);
    }
    out
}

/// 中英文模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// 中文：字母进组词 buffer，空格上屏候选
    #[default]
    Chinese,
    /// 英文：什么都不拦，按键原样转发（等于这台机器上没装输入法）
    English,
}

impl Mode {
    pub fn toggle(self) -> Mode {
        match self {
            Mode::Chinese => Mode::English,
            Mode::English => Mode::Chinese,
        }
    }

    /// 切换提示上显示的那个字
    pub fn label(self) -> &'static str {
        match self {
            Mode::Chinese => "中",
            Mode::English => "英",
        }
    }
}

/// 哪些按键用来切中英文
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToggleKeys {
    /// Ctrl + 空格（中文输入法的老习惯）
    pub ctrl_space: bool,
    /// 轻按一下 Shift（按下到抬起之间没按别的键）
    pub shift_tap: bool,
}

impl Default for ToggleKeys {
    fn default() -> Self {
        // 默认只开 Ctrl+空格：Shift 太容易误触了，想要的人自己开
        Self {
            ctrl_space: true,
            shift_tap: false,
        }
    }
}

impl ToggleKeys {
    /// 解析配置里的写法。写空数组就是不想要切换键
    pub fn parse(keys: &[String]) -> Result<Self, String> {
        let mut parsed = ToggleKeys {
            ctrl_space: false,
            shift_tap: false,
        };
        for key in keys {
            match key.trim().to_ascii_lowercase().as_str() {
                "ctrl+space" => parsed.ctrl_space = true,
                "shift" => parsed.shift_tap = true,
                other => {
                    return Err(format!(
                        "不认识的切换键 {other:?}：可以写 \"ctrl+space\" 或 \"shift\"，                         不想要切换键就写空数组"
                    ));
                }
            }
        }
        Ok(parsed)
    }

    pub fn enabled(&self) -> bool {
        self.ctrl_space || self.shift_tap
    }
}

/// 哪些按键用来在候选框里整页翻页
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageKeys {
    /// ↑ / ↓ 方向键（未启用时，组词中 ↑/↓ 改为上下逐个切换候选）
    pub arrows: bool,
    /// PageUp / PageDown
    pub page: bool,
    /// Tab / Shift+Tab（多页时整页翻页；未启用时始终逐个切换候选）
    pub tab: bool,
    /// `-` / `=`（传统微软拼音习惯）
    pub minus_equal: bool,
    /// `[` / `]`（Rime / 开发者习惯，开启后优先于以词定字）
    pub bracket: bool,
    /// `,` / `.`（关闭中文标点时生效）
    pub comma_period: bool,
}

impl Default for PageKeys {
    fn default() -> Self {
        // 默认用 ↑/↓ 和 PageUp/PageDown 整页翻页；Tab/Shift+Tab 默认逐个切换候选，
        // 释放 `-` `=` 与 `[` `]`（均可通过 `engine.page_keys` 自定义）
        Self {
            arrows: true,
            page: true,
            tab: false,
            minus_equal: false,
            bracket: false,
            comma_period: false,
        }
    }
}

impl PageKeys {
    /// 解析配置里的写法。写空数组就是不启用整页翻页键
    pub fn parse(keys: &[String]) -> Result<Self, String> {
        let mut parsed = Self {
            arrows: false,
            page: false,
            tab: false,
            minus_equal: false,
            bracket: false,
            comma_period: false,
        };
        for key in keys {
            match key.trim().to_ascii_lowercase().as_str() {
                "arrows" | "up+down" => parsed.arrows = true,
                "page" | "pgup+pgdn" | "pageup+pagedown" => parsed.page = true,
                "tab" | "tab+shift" => parsed.tab = true,
                "minus_equal" | "-=" | "-" => parsed.minus_equal = true,
                "bracket" | "[]" => parsed.bracket = true,
                "comma_period" | ",." => parsed.comma_period = true,
                other => {
                    return Err(format!(
                        "不认识的翻页键 {other:?}：可选 \"arrows\"（↑/↓）、\"page\"（PageUp/PageDown）、\"tab\"（Tab/Shift+Tab）、\"minus_equal\"（-/=）、\"bracket\"（[/]）、\"comma_period\"（,/.）"
                    ));
                }
            }
        }
        Ok(parsed)
    }
}

/// 组词中 `←` / `→` 方向键的行为模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LeftRightMode {
    /// 移动预编辑编码光标，方便在拼音中间插删改字（默认）
    #[default]
    Cursor,
    /// 在候选词之间左右逐个切换选中项（挪出本页自动翻页）
    Candidate,
}

impl LeftRightMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cursor" | "edit" | "光标" => Ok(Self::Cursor),
            "candidate" | "select" | "选词" => Ok(Self::Candidate),
            other => Err(format!(
                "不认识的左右键模式 {other:?}：可选 \"cursor\"（编码光标编辑）或 \"candidate\"（左右逐个选词）"
            )),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cursor => "cursor",
            Self::Candidate => "candidate",
        }
    }
}

/// 英文/代码词里常见的连接符号：在英文或非拼音串后输入它们时直接并入原文，不触发中文上屏
fn is_code_connector(ch: char) -> bool {
    matches!(ch, '-' | '_' | '.' | '/' | ':' | '@' | '+')
}

/// 是否为汉字（CJK 统一表意文字及常见扩展区），用于盘古之白边界判定
fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2A6DF
            | 0x2A700..=0x2B73F
            | 0x2B740..=0x2B81F
            | 0x2B820..=0x2CEAF
            | 0x2CEB0..=0x2EBEF
            | 0x30000..=0x3134F
    )
}

/// 两个相邻字符之间是否需要自动补一个半角空格（汉字与 ASCII 字母/数字交界）
fn needs_auto_space(prev: char, next: char) -> bool {
    (is_cjk_char(prev) && next.is_ascii_alphanumeric())
        || (prev.is_ascii_alphanumeric() && is_cjk_char(next))
}

/// 引擎的行为开关（都来自配置文件）
#[derive(Debug, Clone)]
pub struct Settings {
    /// 候选框一页显示几个
    pub limit: usize,
    /// 中文模式下把半角标点打成全角（`中文标点`）
    pub chinese_punctuation: bool,
    /// 上屏后联想下一个词（按用户之前打过的相邻词推荐），默认关
    pub predict: bool,
    /// 记录个人词频、自造句与相邻词搭配到 `user.db`；关闭后进入隐私模式（只读不写）
    pub learn: bool,
    /// 以词定字：组词中按 `[` 取当前选中词的首字、按 `]` 取尾字（未启用 `bracket` 翻页时生效）
    pub bracket_pick: bool,
    /// 自定义短语表（`snippets.toml` + `config.toml` 的 `[snippets]`）
    pub snippets: snippets::Snippets,
    /// 中英文自动加空格（盘古之白）：在连续提交的汉字与 ASCII 字母/数字交界自动补半角空格
    pub auto_space: bool,
    /// 内联快捷计算器与金额大写（`=` 前缀触发）
    pub calculator: bool,
    /// 快捷特殊符号面板（`/` 前缀触发）
    pub quick_symbol: bool,
    /// 繁体中文输出（离线内置简→繁转换；个人学习仍按简体记录以无缝互通）
    pub traditional: bool,
    /// 首字母大写自动进英文补全（如中文模式下直接敲 `Hello` / `NixOS`）
    pub capital_english: bool,
    /// 一次准备多少个候选（翻页能翻多深）
    pub pool: usize,
    /// 用哪些键切中英文
    pub toggle_keys: ToggleKeys,
    /// 用哪些键在候选框里整页翻页
    pub page_keys: PageKeys,
    /// 组词中 `←` / `→` 方向键的行为（`cursor` 编码光标编辑 | `candidate` 逐个选词）
    pub left_right: LeftRightMode,
    /// 启动时是中文还是英文
    pub start_mode: Mode,
    /// 切换模式时在光标处弹一下"中/英"
    pub indicator: bool,
    /// 要不要英文候选（`hel` + 空格 → `hello`）
    pub english: bool,
    /// 英文词表文件（`[english] path`）：没有它就退回二进制里那份兜底
    pub english_path: Option<std::path::PathBuf>,
    /// 自己额外加的英文词（`[english] extra`），排在最前面
    pub english_extra: Option<std::path::PathBuf>,
    /// 启用的英文分类词包文件列表（`packs/english/*.txt`）
    pub english_packs: Vec<std::path::PathBuf>,
    /// 一次最多给几个英文候选
    pub english_limit: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            limit: 7,
            chinese_punctuation: true,
            predict: false,
            learn: true,
            bracket_pick: true,
            snippets: snippets::Snippets::default(),
            auto_space: false,
            calculator: true,
            quick_symbol: true,
            traditional: false,
            capital_english: false,
            pool: 90,
            toggle_keys: ToggleKeys::default(),
            page_keys: PageKeys::default(),
            left_right: LeftRightMode::default(),
            start_mode: Mode::Chinese,
            indicator: true,
            english: true,
            english_path: None,
            english_extra: None,
            english_packs: Vec::new(),
            english_limit: 5,
        }
    }
}

/// 中文标点：中文模式下这些半角符号打成全角（搜狗/fcitx 的常规映射）。
/// `"` 与 `'` 由 `Engine::map_chinese_punctuation` 按开闭状态成对交替输出 `“`/`”`、`‘`/`’`；
/// 没列进来的（`-` `=` `@` `#` `%` `&` `*` `/` 之类）照旧原样
const CHINESE_PUNCTUATION: &[(char, &str)] = &[
    (',', "，"),
    ('.', "。"),
    ('?', "？"),
    ('!', "！"),
    (';', "；"),
    (':', "："),
    ('(', "（"),
    (')', "）"),
    ('[', "【"),
    (']', "】"),
    ('{', "「"),
    ('}', "」"),
    ('<', "《"),
    ('>', "》"),
    ('\\', "、"),
    ('_', "——"),
    ('^', "……"),
    ('$', "￥"),
    ('~', "～"),
];

/// 这个字符对应的中文标点（没有就是 None）
fn chinese_punctuation(ch: char) -> Option<&'static str> {
    CHINESE_PUNCTUATION
        .iter()
        .find(|(code, _)| *code == ch)
        .map(|(_, text)| *text)
}

/// 组词状态的一份快照 = 候选框要显示的全部内容。
///
/// 引擎每次改变状态都把这个整体交出去，界面层不用反着问引擎"现在该显示啥"，
/// 也就不会出现"引擎里已经换了、界面上还是旧的"这种不同步。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Preedit {
    /// 预编辑串：交给应用显示在输入框里的原文（拼音）
    pub text: String,
    /// 编码编辑光标在 `text` 中的 UTF-8 字节偏移（默认在末尾 `text.len()`）
    pub cursor_byte: usize,
    /// **当前这一页**的候选词。空 = 没在组词
    pub candidates: Vec<String>,
    /// 这一页里选中的是第几个（从 0 开始）
    pub selected: usize,
    /// 第几页（从 0 开始）和一共几页 —— 候选框靠它画右下角那个 "2/9"
    pub page: usize,
    pub pages: usize,
}

impl Preedit {
    /// 选中的那个候选词（空格上屏的就是它）
    pub fn current(&self) -> Option<&str> {
        self.candidates.get(self.selected).map(String::as_str)
    }
}

/// 一个候选：要上屏的文字 + 它**吃掉输入里的几个字符**。
///
/// `consumed` 是"分段上屏"的关键：`nihaoma` 里「你好」只吃前 5 个字符，
/// 上屏之后 `ma` 还留在预编辑里接着选 —— 不用一次性把整串匹配完
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub text: String,
    /// 吃掉的字符数（按 `char` 数，不是字节）
    pub consumed: usize,
    /// 这是"用户自己拼过的话"（`user_phrase` 里的），不是词库里的词 —— 按 Del 能删
    pub learned: bool,
    /// 词库里**本来就有**这个词条（`word` 表命中）。
    /// 黑名单（`user_hidden`）只对"不是词库里的"候选生效 ——
    /// 词库里的词再怎么删也删不掉，不然一次误操作就永久少一个正常候选
    pub from_dict: bool,
    /// 内置英文词表补出来的（`hel` → `hello`）—— 按 Del 是"这个词以后别给我了"
    pub english: bool,
    /// 查不到任何候选时贴出来的**原文**（`wm`、`zzzz`）。
    /// 它不是词库里的词、也不是补全：上屏它不该记用户词频，
    /// 按 Del 也不该当成"自己拼的句子"删掉
    pub raw: bool,
    /// 上屏后按个人 bigram 联想出来的下一个词（`consumed = 0`，按 Del 可忘掉这条搭配）
    pub predicted: bool,
    /// 整句候选切出来的词段（如 `["今天", "天气", "很好"]`），供引擎学习词段 bigram 与衔接尾词
    pub segments: Vec<String>,
    /// 该候选对应的规范输入码（如 `"ne"`、`"ni hao"`、`"wqiy"`），用于按码隔离个人调频，
    /// 避免多音字或表情跨读音串频
    pub code: Option<String>,
}

impl Candidate {
    /// 把整串输入都吃掉（整词、整句都是这种）
    pub fn whole(text: impl Into<String>, input: &str) -> Self {
        Self {
            text: text.into(),
            consumed: input.chars().count(),
            learned: false,
            from_dict: false,
            english: false,
            raw: false,
            predicted: false,
            segments: Vec::new(),
            code: None,
        }
    }

    /// 只吃掉前 `consumed` 个字符，剩下的留给下一轮
    pub fn partial(text: impl Into<String>, consumed: usize) -> Self {
        Self {
            text: text.into(),
            consumed,
            learned: false,
            from_dict: false,
            english: false,
            raw: false,
            predicted: false,
            segments: Vec::new(),
            code: None,
        }
    }

    /// 上屏后按个人 bigram 联想出来的下一个词（`consumed = 0`，按 Del 可忘掉这条搭配）
    pub fn prediction(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            consumed: 0,
            learned: false,
            from_dict: false,
            english: false,
            raw: false,
            predicted: true,
            segments: Vec::new(),
            code: None,
        }
    }

    /// 给整句候选挂上 Viterbi 切分出的词段
    pub fn with_segments(mut self, segments: Vec<String>) -> Self {
        self.segments = segments;
        self
    }

    /// 给候选挂上规范输入码（供按码记录/清除个人词频）
    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    /// 用户自己拼出来的整句（按 Del 能删掉）
    pub fn learned(mut self) -> Self {
        self.learned = true;
        self
    }

    /// 词库里本来就有这个词条（Del 删不掉）
    pub fn from_dict(mut self) -> Self {
        self.from_dict = true;
        self
    }

    /// 英文词表补出来的（Del = 这个词以后不再出现）
    pub fn english(mut self) -> Self {
        self.english = true;
        self
    }

    /// 查不到候选时贴出来的原文（上屏不记词频，见 [`Candidate::raw`]）
    pub fn as_raw(mut self) -> Self {
        self.raw = true;
        self
    }
}

/// 挑一个候选的结果：整串都吃掉了，还是只吃了一段
#[derive(Debug, Clone, PartialEq, Eq)]
enum Picked {
    Whole(String),
    /// 上屏 `text`，剩下的拼音接着组（`rest` 是新的预编辑快照）
    Part {
        text: String,
        rest: Preedit,
    },
}

/// 引擎的决定，协议层照着执行
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// 组词状态变了：预编辑串 / 候选列表 / 选中的候选，都在这份快照里
    ///（没在组词时 `candidates` 为空，界面层就该把候选框收起来）
    UpdatePreedit(Preedit),
    /// 把这段文本提交给应用
    Commit(String),
    /// 先把这段文本上屏，再接着显示剩下的预编辑（分段上屏：选了「你好」还剩 `ma`）
    CommitAndContinue(String, Preedit),
    /// 先把这段文本提交给应用，再把这个按键原样转发（敲符号时用）。
    /// 顺序不能反：符号得排在上屏的文字后面，不然屏幕上会变成 ",你好"
    CommitAndForward(String),
    /// 在候选框那儿弹一句话（"删掉了「你好马」"之类），预编辑不动
    Notice(String),
    /// 原样转发给应用（走虚拟键盘）
    Forward,
    /// 吃掉，什么都不做（它的抬起事件也会被吃掉）
    Swallow,
}

/// 候选字形覆盖判定器（由前端 UI 注入，返回 `true` 表示当前字体可正常渲染）
pub type GlyphFilter = Box<dyn Fn(&str) -> bool>;

/// 输入法引擎
pub struct Engine {
    /// 词库（SQLite）
    dict: Dict,
    /// 输入方案：全拼 / 双拼 / 码表
    scheme: Box<dyn Scheme>,
    /// 候选框一页显示几个
    limit: usize,
    /// 一次准备多少个候选（翻页用）
    pool_size: usize,
    /// 候选池：一次多取一些，"翻页"就是在这个池子里挪游标，不用重新查库
    pool: Vec<Candidate>,
    /// 现在中文还是英文
    mode: Mode,
    /// 切换键
    toggle: ToggleKeys,
    /// 候选框整页翻页键
    page_keys: PageKeys,
    /// 组词中 `←` / `→` 方向键行为（编码光标编辑 / 逐个选词）
    left_right: LeftRightMode,
    /// 切换时要不要弹提示（协议层问它）
    indicator: bool,
    /// 中文标点：中文模式下把 `,` `.` `?` 这些打成 `，` `。` `？`
    chinese_punctuation: bool,
    /// 上屏后联想下一个词
    predict: bool,
    /// 全局学习开关（false = 隐私模式，只读词库与已有偏好，不写入 user.db）
    learn: bool,
    /// 以词定字开关（`[` 取首字、`]` 取尾字）
    bracket_pick: bool,
    /// 自定义短语表（支持静态与 `{date}`/`{time}`/`{iso}`/`{uuid}` 动态模板）
    snippets: snippets::Snippets,
    /// 中英文自动加空格开关（盘古之白）
    auto_space: bool,
    /// 内联快捷计算器开关（`=` 前缀触发）
    calculator: bool,
    /// 快捷特殊符号面板开关（`/` 前缀触发）
    quick_symbol: bool,
    /// 繁体输出开关
    traditional: bool,
    /// 首字母大写自动进英文补全开关
    capital_english: bool,
    /// 上一次落入当前输入框的末尾字符（供盘古之白判断中英边界；失焦/移动光标/退格时清空）
    last_committed_tail: Option<char>,
    /// 当前焦点是否处于敏感输入框（如浏览器无痕窗口 / 密码框），由平台前端通知
    sensitive: bool,
    /// 上一次上屏的词（用来记个人 bigram 并按上文重排候选）
    prev_word: Option<String>,
    /// 可选的字形覆盖检查器（由 UI 前端注入，如 `Painter::glyph_checker`）：
    /// 自动跳过当前系统字体完全无法渲染（会显示「口中间一个叉」缺字框）的极生僻字候选
    glyph_filter: Option<GlyphFilter>,
    /// 英文候选词表（`[english] enabled = false` 时是 None，那就一个英文候选都不出）
    english: Option<english::Words>,
    /// 一次最多给几个英文候选
    english_limit: usize,
    /// Shift 按下之后还没抬起来，且中间没按别的键（"轻按 Shift"用）
    shift_tap: bool,
    /// 中文双引号 / 单引号配对状态（false = 下次出左引号“/‘，true = 下次出右引号”/’）
    double_quote_open: bool,
    single_quote_open: bool,
    /// 紧邻上一键若刚上屏了中文引号，记下种类，方便立刻按退格删除时回滚开闭状态
    last_quote: Option<QuoteKind>,
    /// 紧邻上一键在非组词态下敲了半角数字：紧随其后的 `.` / `:` 保持半角（`3.14`、`0.8.1`、`12:30`）
    after_digit: bool,

    /// 攒着的东西：要么是拼音（全小写），要么是英文原文（混进了大写字母）
    buffer: String,
    /// 编码编辑光标在 `buffer` 中的字符位置（`0..=buffer.chars().count()`）
    edit_cursor: usize,
    /// 选中的是**池子里**第几个候选（当前是第几页由它算出来）
    cursor: usize,
    /// 被我们吃掉的按键：它们的抬起事件也得吃掉，
    /// 否则应用会收到"没按下就直接抬起"，修饰键状态可能错乱
    consumed: Vec<u32>,

    /// 这次输入里用户已经挑过的部分（键 + 文字）：整句拼完之后存进词库，
    /// 下次敲同一串键就直接给这个句子
    picked_keys: String,
    picked_text: String,
    /// 挑过几段（挑过 2 段以上才算"他自己拼的句子"，值得记）
    picked_parts: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuoteKind {
    Double,
    Single,
}

impl Engine {
    pub fn new(dict: Dict, scheme: Box<dyn Scheme>, settings: Settings) -> Self {
        Self {
            dict,
            scheme,
            limit: settings.limit.max(1),
            pool_size: settings.pool.max(settings.limit.max(1)),
            pool: Vec::new(),
            picked_keys: String::new(),
            picked_text: String::new(),
            picked_parts: 0,
            mode: settings.start_mode,
            toggle: settings.toggle_keys,
            page_keys: settings.page_keys,
            left_right: settings.left_right,
            indicator: settings.indicator,
            chinese_punctuation: settings.chinese_punctuation,
            predict: settings.predict,
            learn: settings.learn,
            bracket_pick: settings.bracket_pick,
            snippets: settings.snippets,
            auto_space: settings.auto_space,
            calculator: settings.calculator,
            quick_symbol: settings.quick_symbol,
            traditional: settings.traditional,
            capital_english: settings.capital_english,
            last_committed_tail: None,
            sensitive: false,
            prev_word: None,
            glyph_filter: None,
            // 词表在这里一次性读进内存（外部文件，读不了就用二进制里那份兜底）。
            // 英文候选关掉的话连读都不读
            english: settings.english.then(|| {
                english::Words::load_with_packs(
                    settings.english_path.as_deref(),
                    settings.english_extra.as_deref(),
                    &settings.english_packs,
                )
            }),
            english_limit: settings.english_limit,
            shift_tap: false,
            double_quote_open: false,
            single_quote_open: false,
            last_quote: None,
            after_digit: false,
            buffer: String::new(),
            edit_cursor: 0,
            cursor: 0,
            consumed: Vec::new(),
        }
    }

    /// 按配置文件建引擎：打开词库、装上方案
    pub fn from_config(config: &Config) -> dict::Result<Self> {
        let (dict, scheme) = config.build_engine_parts()?;
        Ok(Self::new(dict, scheme, config.settings()?))
    }

    /// 按配置文件建引擎，但显式指定用户数据文件路径（供 `pliers lookup` 挂临时副本只读试打）
    pub fn from_config_with_user_path(
        config: &Config,
        user_path: &std::path::Path,
    ) -> dict::Result<Self> {
        let (dict, scheme) = config.build_engine_parts_with_user_path(user_path)?;
        Ok(Self::new(dict, scheme, config.settings()?))
    }

    /// 注入或清除候选字形覆盖过滤器（前端 UI 在字体就绪/切换皮肤后调用）
    pub fn set_glyph_filter(&mut self, filter: Option<GlyphFilter>) {
        self.glyph_filter = filter;
        if !self.buffer.is_empty() {
            self.refresh_pool();
            self.cursor = 0;
        }
    }

    /// 现在中文还是英文
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// 是否处于繁体中文输出模式
    pub fn traditional(&self) -> bool {
        self.traditional
    }

    /// 切换简体 / 繁体输出模式
    pub fn set_traditional(&mut self, traditional: bool) {
        self.traditional = traditional;
    }

    /// 按当前简繁开关格式化单个候选词的展示与上屏文本（英文词保持原样）
    fn format_output(&self, text: &str, is_english: bool) -> String {
        if self.traditional && !is_english {
            zhconv::to_traditional(text)
        } else {
            text.to_string()
        }
    }

    /// 直接定模式（换配置重建引擎之后，把用户原来在用的模式接上）。
    /// 顺手清掉组词状态 —— 换了方案，旧的拼音串已经没有意义
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.prev_word = None;
        self.last_committed_tail = None;
        self.clear_composing();
    }

    /// 把"正在打的这串"塞回来（改配置重建引擎之后用：`pliers set` 不该把打到一半的拼音弄丢）。
    /// 候选会按当前方案重新查一遍
    pub fn set_text(&mut self, text: &str) {
        self.buffer.clear();
        self.buffer.push_str(text);
        self.edit_cursor = self.buffer.chars().count();
        self.cursor = 0;
        self.refresh_pool();
    }

    /// 切换模式时要不要弹个提示（协议层问它）
    pub fn indicator(&self) -> bool {
        self.indicator
    }

    /// 设置当前输入框是否敏感（无痕窗口 / 密码框等）。
    /// 敏感态下允许正常打字，但绝不写入 `user.db`，并清空跨框 `prev_word` 防止隐私泄漏。
    pub fn set_sensitive(&mut self, sensitive: bool) {
        self.sensitive = sensitive;
        if sensitive {
            self.prev_word = None;
            self.forget_picks();
        }
    }

    /// 当前是否允许将选词结果写入 `user.db`（需全局开启学习且不在敏感输入框内）
    pub fn learning(&self) -> bool {
        self.learn && !self.sensitive
    }

    /// 现在用的是哪套方案（日志/查库名）
    pub fn scheme_name(&self) -> &str {
        self.scheme.name()
    }

    /// 方案的展示名称（托盘/状态栏/CLI 用）
    pub fn scheme_label(&self) -> String {
        self.scheme.label()
    }

    /// 英文词表里有多少词（没开英文候选就是 None）—— `pliers status` 报数用
    pub fn english_words(&self) -> Option<usize> {
        self.english.as_ref().map(english::Words::len)
    }

    /// 英文词表是从哪儿来的（外部文件 / 内置兜底）—— `pliers status` 报给人看
    pub fn english_source(&self) -> Option<String> {
        self.english.as_ref().map(|words| words.source().label())
    }

    /// 词库体检数字（词条数、单字、用户词频）—— `pliers status` 报数用。
    /// 导入工具把总数写进了 `meta`，所以这里是读小抄，不会去扫 100 万行
    pub fn dict_stats(&self) -> dict::Result<dict::Stats> {
        self.dict.stats()
    }

    /// 预编辑串原文（拼音 / 码）
    pub fn text(&self) -> &str {
        &self.buffer
    }

    /// 当前编码光标在 `self.buffer` 中的 UTF-8 字节偏移
    fn edit_cursor_byte(&self) -> usize {
        self.buffer
            .char_indices()
            .nth(self.edit_cursor)
            .map_or(self.buffer.len(), |(idx, _)| idx)
    }

    /// 在当前编码光标位置插入一个字符，并将光标右移一格
    fn insert_char(&mut self, ch: char) {
        let byte_idx = self.edit_cursor_byte();
        self.buffer.insert(byte_idx, ch);
        self.edit_cursor += 1;
    }

    /// 删除编码光标左侧的一个字符（若已在开头则无操作）
    fn backspace_char(&mut self) {
        if self.edit_cursor == 0 {
            return;
        }
        let target_char = self.edit_cursor - 1;
        if let Some((byte_idx, _)) = self.buffer.char_indices().nth(target_char) {
            self.buffer.remove(byte_idx);
            self.edit_cursor -= 1;
        }
    }

    /// 若编码光标不在末尾，删除光标右侧的一个字符并返回 `true`；已在末尾时返回 `false`
    fn delete_char_forward(&mut self) -> bool {
        let len = self.buffer.chars().count();
        if self.edit_cursor >= len {
            return false;
        }
        if let Some((byte_idx, _)) = self.buffer.char_indices().nth(self.edit_cursor) {
            self.buffer.remove(byte_idx);
            return true;
        }
        false
    }

    /// 现在这一屏该显示什么：当前页的候选 + 这一页里选中的是第几个 + 编码光标字节位置
    pub fn preedit(&self) -> Preedit {
        let page = self.page();
        let start = page * self.limit;
        let end = (start + self.limit).min(self.pool.len());
        Preedit {
            text: self.buffer.clone(),
            cursor_byte: self.edit_cursor_byte(),
            candidates: self.pool[start..end]
                .iter()
                .map(|candidate| self.format_output(&candidate.text, candidate.english))
                .collect(),
            selected: self.cursor.saturating_sub(start),
            page,
            // 池子是空的就算 0 页，候选框那边看到 candidates 为空就会收起来
            pages: self.pool.len().div_ceil(self.limit),
        }
    }

    /// 现在在第几页
    fn page(&self) -> usize {
        self.cursor / self.limit
    }

    /// 现在这一页的第一个候选在池子里的下标
    fn page_start(&self) -> usize {
        self.page() * self.limit
    }

    /// 当前是否处于内联快捷计算器模式（`=` 开头）
    fn in_calc_mode(&self) -> bool {
        self.calculator && self.buffer.starts_with('=')
    }

    /// 当前是否处于快捷特殊符号模式（`/` 开头）
    fn in_symbol_mode(&self) -> bool {
        self.quick_symbol && self.buffer.starts_with('/')
    }

    /// 这串是不是"英文/代码原文"：里面混着大写字母或连接符号（`- _ . / : @ +` 等）。
    /// 是的话不再匹配中文拼音，但会把原文（以及纯字母时的大小写感知英文补全）保留在选词框内，
    /// 避免选词框突然消失；默认选中原文，空格/回车直接上屏
    fn literal(&self) -> bool {
        self.buffer
            .chars()
            .any(|c| c.is_ascii_uppercase() || is_code_connector(c))
    }

    /// 当前组词缓冲是否处于英文/代码上下文（不像拼音，或当前选中候选已经是英文/原文）
    fn english_or_code_buffer(&self) -> bool {
        if self.buffer.is_empty() {
            return false;
        }
        if !self.scheme.looks_pinyin(&self.buffer) {
            return true;
        }
        self.pool
            .get(self.cursor)
            .is_some_and(|c| c.english || c.raw)
    }

    /// 问方案要候选。查一次库，把候选池灌满（只在输入变了的时候调 ——
    /// 翻页/换选中都只是挪游标，不重新查）。
    ///
    /// 一个都查不到时**不会让候选池空着**：把原文当成一个候选贴出来（[`Candidate::raw`]）。
    /// 这样候选框始终有东西显示 —— 在终端这类不画预编辑的应用里，
    /// 空候选框看起来就像"输入法没反应"；空格照样把原文交出去
    fn refresh_pool(&mut self) {
        if self.buffer.is_empty() {
            self.pool.clear();
            return;
        }
        if self.in_calc_mode() {
            self.pool = calc::candidates(&self.buffer)
                .into_iter()
                .map(|text| Candidate::whole(text, &self.buffer).as_raw())
                .collect();
            self.pool.truncate(self.pool_size);
            return;
        }
        if self.in_symbol_mode() {
            let mut items: Vec<Candidate> = symbols::candidates(&self.buffer)
                .into_iter()
                .map(|text| Candidate::whole(text, &self.buffer).as_raw())
                .collect();
            if let Some(can_render) = self.glyph_filter.as_deref() {
                let raw_buf = self.buffer.as_str();
                let has_any = items.iter().any(|c| c.text == raw_buf || can_render(&c.text));
                if has_any {
                    items.retain(|c| c.text == raw_buf || can_render(&c.text));
                }
            }
            self.pool = items;
            self.pool.truncate(self.pool_size);
            return;
        }
        if self.literal() {
            // 带大写的串（`nN`、`heL`、`nixOS`）不再匹配中文拼音，
            // 但保留原文在选词框首位（并附带大小写感知的英文补全），不让选词框消失
            self.pool = self.literal_candidates();
            self.inject_dynamic_datetime();
            self.inject_snippets();
            self.pool.truncate(self.pool_size);
            return;
        }
        // 1) 用户自己拼过的整串（分段挑出来的句子）：这是他自己的选择，排最前
        self.pool = self
            .dict
            .phrases(&self.buffer, self.limit)
            .into_iter()
            .map(|text| Candidate::whole(text, &self.buffer).learned())
            .collect();
        // 2) 英文补全：只有这串字母**不像拼音**的时候才给（`shou` 不该冒出 `should`）。
        //    `hello` 的第一个候选就是 `hello`，`hel` 出 help/hello/hell。
        //    英文和中文**交错着排**，别让一排英文把中文全挤到后面（见 [`mix`]）
        let english = self.english_candidates();
        // 3) 方案给的：整词、整句、以及"只匹配前面一段"的候选（带 consumed），并透传上文词
        let mut chinese = self.scheme.candidates_with_context(
            &self.dict,
            &self.buffer,
            self.prev_word.as_deref(),
            self.pool_size,
        );
        // 有上文时，按「个人整词 bigram 优先 + 强静态二元搭配」把匹配上文的整串候选往前挪
        //（绝不把分段候选顶到整词前面；也不按整句首字 `segments[0]` 抢位，避免「的 → 是」
        // 把单字拆出的「是后/是见」顶到「时候/时间」前面 —— 整句首词衔接已由 Viterbi 内部处理）
        if let Some(prev) = self.prev_word.as_deref() {
            let buffer_chars = self.buffer.chars().count();
            let whole_end = chinese
                .iter()
                .take_while(|c| c.consumed >= buffer_chars)
                .count();
            let top_base = chinese
                .first()
                .and_then(|c| {
                    c.code
                        .as_deref()
                        .and_then(|code| self.dict.base_weight(self.scheme.name(), code, &c.text))
                })
                .unwrap_or(0);
            chinese[..whole_end].sort_by_key(|c| {
                // 单字多音字保护：若该字从未在当前读音下被选过，且要么只在别的读音下用过
                //（如 `ne`→呢 不该在「的 + ni」时顶掉「你」），要么当前读音基础权重极冷门
                //（< 首位权重的 1/20），则不允许上文 bigram 把它跨读音提权到首位
                if c.text.chars().count() == 1
                    && let Some(code) = c.code.as_deref()
                {
                    if self.dict.has_only_other_code_usage(code, &c.text) {
                        return std::cmp::Reverse(0);
                    }
                    if top_base > 0
                        && self.dict.boost_count_for(code, &c.text) == 0
                        && self
                            .dict
                            .base_weight(self.scheme.name(), code, &c.text)
                            .is_some_and(|w| w.saturating_mul(20) < top_base)
                    {
                        return std::cmp::Reverse(0);
                    }
                }
                let whole_cnt = self.dict.bigram_count(prev, &c.text);
                let score = if whole_cnt > 0 {
                    10_000 + whole_cnt.min(dict::USER_BOOST_CAP) * 100
                } else {
                    let static_b = lm::bigram_bonus(prev, &c.text);
                    if static_b >= 2.8 {
                        (static_b * 100.0) as i64
                    } else {
                        0
                    }
                };
                std::cmp::Reverse(score)
            });
        }
        for candidate in mix(english, chinese) {
            if !self.pool.iter().any(|old| old.text == candidate.text) {
                self.pool.push(candidate);
            }
        }
        // 用户按 Del 删过的：这串键上不再出现。
        // 但**词库里本来就有**的候选不受影响 —— 那些删不掉（早先版本误删留下的黑名单
        // 也就自动失效了，不用手工清库）
        let hidden = self.dict.hidden(&self.buffer);
        if !hidden.is_empty() {
            self.pool
                .retain(|candidate| candidate.from_dict || !hidden.contains(&candidate.text));
        }
        // 过滤当前系统字体完全渲染不出来的极生僻字（避免候选框出现「口中间一个叉」豆腐块）；
        // 始终保留原文、英文词与用户自造词，且若全都被滤空则退回保留原候选列表。
        if let Some(can_render) = self.glyph_filter.as_deref() {
            let has_renderable = self.pool.iter().any(|c| {
                c.raw || c.english || c.learned || can_render(&c.text)
            });
            if has_renderable {
                self.pool.retain(|c| {
                    c.raw || c.english || c.learned || can_render(&c.text)
                });
            }
        }
        self.pool.truncate(self.pool_size);
        // 一个候选都没有：把原文贴出来（见函数头的说明）。注意不能在这里
        // 借 `self.buffer` 的同时改 `self.pool`，先克隆一份
        if self.pool.is_empty() {
            let text = self.buffer.clone();
            self.pool
                .push(Candidate::whole(text.clone(), &text).as_raw());
        }
        // 命中时间/日期/星期/uuid/iso 等内置动态触发词与用户自定义短语时，
        // 注入实时结果（不写入 user.db）
        self.inject_dynamic_datetime();
        self.inject_snippets();
        self.pool.truncate(self.pool_size);
    }

    /// 注入自定义短语（匹配当前输入串或首位候选词）：
    /// - 若当前仅有原文兜底（如 `shrug`、`myaddr`），短语排第 1 位，空格直接上屏；
    /// - 若已有正常中/英文词（如 `mail`、`邮箱`），短语排第 2 位，不抢占常规选词。
    fn inject_snippets(&mut self) {
        if self.snippets.is_empty() {
            return;
        }
        let buffer_chars = self.buffer.chars().count();
        let top = self
            .pool
            .first()
            .filter(|c| c.consumed >= buffer_chars)
            .map(|c| c.text.as_str());
        let dt = self.dict.local_datetime(0);
        let hits = self.snippets.lookup(&self.buffer, top, dt);
        if hits.is_empty() {
            return;
        }
        let only_raw = self.pool.len() == 1 && self.pool[0].raw;
        let mut insert_at = if only_raw { 0 } else { 1.min(self.pool.len()) };
        for text in hits {
            if !self.pool.iter().any(|old| old.text == text) {
                self.pool
                    .insert(insert_at, Candidate::whole(text, &self.buffer).as_raw());
                insert_at += 1;
            }
        }
    }

    /// 动态时间/日期/开发者模板候选：输入「时间/日期/今天/明天/昨天/现在/星期/周几/时间戳」或英文
    /// `time`/`date`/`today`/`tomorrow`/`yesterday`/`now`/`datetime`/`week`/`timestamp`/`iso`/`uuid`
    /// （不区分大小写）时，在次位（第 2 位起）插入实时生成的结果，不抢占第 1 位，也不记入用户词频。
    fn inject_dynamic_datetime(&mut self) {
        let Some(first) = self.pool.first() else {
            return;
        };
        let buffer_chars = self.buffer.chars().count();
        if first.consumed < buffer_chars {
            return;
        }
        let top = first.text.as_str();
        let lower_buf = self.buffer.to_ascii_lowercase();
        let kind = match (top, lower_buf.as_str()) {
            ("时间", _) | (_, "time") => Some(DateTimeKind::Time),
            ("现在", _) | (_, "now" | "datetime") => Some(DateTimeKind::DateTime),
            ("日期" | "今天", _) | (_, "date" | "today") => Some(DateTimeKind::Date(0)),
            ("明天", _) | (_, "tomorrow") => Some(DateTimeKind::Date(1)),
            ("昨天", _) | (_, "yesterday") => Some(DateTimeKind::Date(-1)),
            ("星期" | "周几" | "星期几", _) | (_, "week" | "weekday") => {
                Some(DateTimeKind::Weekday)
            }
            ("时间戳", _) | (_, "timestamp") => Some(DateTimeKind::Timestamp),
            (_, "iso") => Some(DateTimeKind::Iso),
            (_, "uuid") => Some(DateTimeKind::Uuid),
            _ => None,
        };
        let Some(kind) = kind else {
            return;
        };
        let formatted = match kind {
            DateTimeKind::Uuid => vec![snippets::generate_uuid_v4()],
            _ => {
                let offset = match kind {
                    DateTimeKind::Date(d) => d,
                    _ => 0,
                };
                let Some(dt) = self.dict.local_datetime(offset) else {
                    return;
                };
                format_dynamic_datetime(kind, dt)
            }
        };
        let mut insert_at = 1usize;
        for text in formatted {
            if !self.pool.iter().any(|old| old.text == text) {
                self.pool
                    .insert(insert_at, Candidate::whole(text, &self.buffer).as_raw());
                insert_at += 1;
            }
        }
    }

    /// 英文补全候选，接进候选池（在"用户自己拼的句子"之后、方案的中文候选之前）。
    ///
    /// 三个前提，缺一不可：
    ///
    /// 1. `[english] enabled = true`（关掉就一个都不出）；
    /// 2. 这串字母**不像拼音**（[`Scheme::looks_pinyin`]）—— 打 `shou` 是在打「手」，
    ///    不该冒出 `should`；打 `hello` 切不出音节，才轮到英文；
    /// 3. 至少两个字母（一个字母永远是拼音的"首字母联想"：`n` 要出你/那/年）；
    ///    两个字母时还至少要有一个元音/半元音 —— `nh`、`wm`、`bj` 这种纯辅音串
    ///    多半是在打简拼或者打错了，拿 `nhs`、`bjorn` 来补全是帮倒忙；
    ///    `go`、`my` 这种照常给
    ///
    /// 排序：用户选过的排前面（跟中文共用 `user_word` 那张表），其余按词频 ——
    /// 词表本身就是按词频排的，所以只要稳定地按"用过没有/用过几次"排一遍就够了
    fn english_candidates(&mut self) -> Vec<Candidate> {
        let Some(words) = &self.english else {
            return Vec::new();
        };
        let letters = self.buffer.chars().count();
        let vowel = self
            .buffer
            .chars()
            .any(|c| matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y'));
        if letters < 2 || self.scheme.looks_pinyin(&self.buffer) || (letters == 2 && !vowel) {
            return Vec::new();
        }
        // 用户按 Del 删过的英文词（黑名单按小写归一化记，不管当前打的是 `con`/`Con`/`ios`/`iOS`）
        let hidden = self.dict.hidden(dict::ENGLISH_HIDE_KEY);
        let mut hits: Vec<(String, i64)> = words
            .candidates(&self.buffer, self.english_limit + hidden.len())
            .into_iter()
            .filter(|word| !hidden.contains(&word.to_ascii_lowercase()))
            .map(|word| (word, 0))
            .collect();
        hits.truncate(self.english_limit);
        if hits.is_empty() {
            return Vec::new();
        }
        let mut keys: Vec<String> = Vec::with_capacity(hits.len() * 2);
        for (word, _) in &hits {
            keys.push(word.clone());
            let lower = word.to_ascii_lowercase();
            if lower != *word {
                keys.push(lower);
            }
        }
        let boosts = self.dict.boosts(&keys);
        for (word, count) in &mut hits {
            let exact = boosts.get(word).copied().unwrap_or(0);
            let lower = boosts.get(&word.to_ascii_lowercase()).copied().unwrap_or(0);
            *count = exact.max(lower);
        }
        // 精确匹配最优先（如打 `nix` 时 `nix` 始终排在 `NixOS` 前面，即使之前选过多次 `NixOS`）；
        // 其余前缀补全按用户使用次数优先，同次数保持词频顺序
        hits.sort_by_key(|(word, count)| {
            (
                !word.eq_ignore_ascii_case(&self.buffer),
                std::cmp::Reverse(*count),
            )
        });
        let mut out: Vec<Candidate> = hits
            .into_iter()
            .map(|(word, _)| Candidate::whole(word, &self.buffer).english())
            .collect();
        // 英文精确词对应的 Emoji（来自 `cn-emoji` 词包的 `scheme = 'english'` 条目）：
        // 排在首位精确英文词之后，不抢占英文第 1 候选
        let lower = self.buffer.to_ascii_lowercase();
        let emojis = self.dict.exact("english", &lower, 3);
        if !emojis.is_empty() {
            let insert_at = usize::from(!out.is_empty());
            for (offset, (emoji, _)) in emojis.into_iter().enumerate() {
                if !out.iter().any(|old| old.text == emoji) {
                    out.insert(
                        insert_at + offset,
                        Candidate::whole(emoji, &self.buffer)
                            .from_dict()
                            .with_code(lower.clone()),
                    );
                }
            }
        }
        out
    }

    /// 大小写混合串的选词框候选：原文稳居第 1 项（空格直接原样上屏），
    /// 若为纯字母且开启英文补全，附加大小写感知的英文词表补全。
    fn literal_candidates(&mut self) -> Vec<Candidate> {
        let mut out = vec![Candidate::whole(self.buffer.clone(), &self.buffer).as_raw()];
        if self.buffer.len() < 2 || !self.buffer.bytes().all(|b| b.is_ascii_alphabetic()) {
            return out;
        }
        let Some(words) = &self.english else {
            return out;
        };
        let lower = self.buffer.to_ascii_lowercase();
        let hidden = self.dict.hidden(dict::ENGLISH_HIDE_KEY);
        let mut hits: Vec<(String, i64)> = words
            .candidates(&lower, self.english_limit + hidden.len())
            .into_iter()
            .filter(|word| !hidden.contains(&word.to_ascii_lowercase()))
            .map(|word| (word, 0))
            .collect();
        hits.truncate(self.english_limit);
        if hits.is_empty() {
            return out;
        }
        let mut keys: Vec<String> = Vec::with_capacity(hits.len() * 2);
        for (word, _) in &hits {
            keys.push(word.clone());
            let low = word.to_ascii_lowercase();
            if low != *word {
                keys.push(low);
            }
        }
        let boosts = self.dict.boosts(&keys);
        for (word, count) in &mut hits {
            let exact = boosts.get(word).copied().unwrap_or(0);
            let low = boosts.get(&word.to_ascii_lowercase()).copied().unwrap_or(0);
            *count = exact.max(low);
        }
        hits.sort_by_key(|(word, count)| {
            (
                !word.eq_ignore_ascii_case(&lower),
                std::cmp::Reverse(*count),
            )
        });

        let all_upper = self.buffer.bytes().all(|b| b.is_ascii_uppercase());
        // 大小写混合/全大写精确匹配英文表情词时（如 `OK`、`Fire`、`LOL`），把表情排在原文后第 2 位
        for (emoji, _) in self.dict.exact("english", &lower, 2) {
            if !out.iter().any(|old| old.text == emoji) {
                out.push(
                    Candidate::whole(emoji, &self.buffer)
                        .from_dict()
                        .with_code(lower.clone()),
                );
            }
        }
        for (word, _) in hits {
            let has_canonical_upper = word.bytes().any(|b| b.is_ascii_uppercase());
            let styled = if all_upper {
                word.to_ascii_uppercase()
            } else if has_canonical_upper {
                // 词表自带规范大小写（如 iOS / Linux / macOS / NixOS / GitHub）时直接用规范形式
                word.clone()
            } else {
                format!("{}{}", self.buffer, &word[self.buffer.len()..])
            };
            if !out.iter().any(|c| c.text == styled) {
                out.push(Candidate::whole(styled, &self.buffer).english());
            }
            // 用户全大写输入（如 `IOS`）时，若词表有混合规范大小写（`iOS`），一并附在后面方便选用
            if all_upper
                && has_canonical_upper
                && !out.iter().any(|c| c.text == word)
            {
                out.push(Candidate::whole(word, &self.buffer).english());
            }
        }
        out
    }

    /// 记下"这一次按下被我们吃掉了"：它的抬起也得吃掉，不然应用会收到一个
    /// 没按下过的抬起。同一个键只记一笔 —— 长按重复会把同一个键喂很多次，
    /// 记成一堆没有意义（抬起时本来就一次清光）
    fn eat(&mut self, keycode: u32) {
        if !self.consumed.contains(&keycode) {
            self.consumed.push(keycode);
        }
    }

    /// 输入框失焦：按住没放的键不会再有抬起事件了，账本一起清掉。
    /// 注意**不动 mode** —— 切到英文之后换个窗口，还是英文
    pub fn reset(&mut self) {
        self.abandon();
        self.prev_word = None;
        self.consumed.clear();
        self.shift_tap = false;
        self.double_quote_open = false;
        self.single_quote_open = false;
        self.last_quote = None;
        self.after_digit = false;
        self.last_committed_tail = None;
    }

    /// 映射中文标点：双引号 `"` 与单引号 `'` 成对交替输出 `“`/`”` 和 `‘`/`’`，其余查固定映射表
    fn map_chinese_punctuation(&mut self, ch: char) -> Option<&'static str> {
        match ch {
            '"' => {
                let out = if self.double_quote_open { "”" } else { "“" };
                self.double_quote_open = !self.double_quote_open;
                self.last_quote = Some(QuoteKind::Double);
                Some(out)
            }
            '\'' => {
                let out = if self.single_quote_open { "’" } else { "‘" };
                self.single_quote_open = !self.single_quote_open;
                self.last_quote = Some(QuoteKind::Single);
                Some(out)
            }
            other => {
                let out = chinese_punctuation(other)?;
                self.last_quote = None;
                Some(out)
            }
        }
    }

    /// 切中英文：正在组的词不能被丢掉，交出来让调用方上屏（返回 Some(原始拼音)）。
    /// 协议层看到 mode 变了会去清预编辑、弹提示
    fn switch_mode(&mut self) -> Option<String> {
        self.mode = self.mode.toggle();
        self.prev_word = None;
        self.last_quote = None;
        self.after_digit = false;
        self.last_committed_tail = None;
        self.take_raw()
    }

    /// 现在是不是挂着"上屏后联想"（预编辑串为空但候选池里有下一词联想）
    fn predicting(&self) -> bool {
        self.buffer.is_empty() && !self.pool.is_empty()
    }

    /// 退掉挂着的联想并清掉上文记忆
    fn dismiss_prediction(&mut self) {
        self.clear_composing();
        self.prev_word = None;
    }

    /// 如果开了联想，把下一个词装进候选池：
    /// 个人 `user_bigram` 优先；冷启动无个人记录时，用内置静态语言模型兜底（并过滤黑名单）
    fn load_predictions(&mut self, prev: &str) -> bool {
        if !self.predict || prev.is_empty() {
            return false;
        }
        let personal = self.dict.next_words(prev, self.pool_size);
        let next = if !personal.is_empty() {
            personal
        } else {
            let hide_key = format!("#predict:{prev}");
            let hidden = self.dict.hidden(&hide_key);
            if hidden.iter().any(|item| item == "*") {
                Vec::new()
            } else {
                lm::predictions(prev, self.pool_size + hidden.len())
                    .into_iter()
                    .filter(|word| !hidden.contains(word))
                    .take(self.pool_size)
                    .collect()
            }
        };
        if next.is_empty() {
            return false;
        }
        self.pool = next.into_iter().map(Candidate::prediction).collect();
        self.cursor = 0;
        true
    }

    /// 放弃这次组词（Esc、切模式、失焦）：连"已经挑了几段"一起忘掉 ——
    /// 用户不要这句话了，没有道理再记进词库
    fn abandon(&mut self) {
        self.clear_composing();
        self.forget_picks();
    }

    /// 组词结束（上屏 / 取消）：只清组词状态，按键账本留着 ——
    /// 刚刚那个键（空格、数字、Esc）的**抬起**还得吃掉，不然应用会收到
    /// 一个"没按下过就抬起"的野按键
    fn clear_composing(&mut self) {
        self.buffer.clear();
        self.edit_cursor = 0;
        self.cursor = 0;
        self.pool.clear();
    }

    /// 处理一个按键，返回该做什么。
    ///
    /// 外面这层只干一件事：**转发出去的按下，它的抬起也得转发**。
    /// 不转发的话应用会以为这个键一直按着 —— 在 X11/XWayland 那边就是一个"卡住的
    /// 退格键"：它会自己一直重复，表现是"我松开了，可再输入什么都被删掉"。
    ///
    /// 为什么要在外面套一层：长按重复会让**同一个物理按键**一会儿被我们吃掉
    /// （删预编辑）、一会儿被转发（预编辑删空之后每一拍都转发给应用），
    /// 账本得跟着这一次的决定走，而不是按下时的第一次决定
    pub fn on_key(&mut self, key: KeyInput) -> Action {
        let action = self.decide(key);
        let action = self.apply_auto_space_action(action, key);
        if key.pressed && matches!(action, Action::Forward | Action::CommitAndForward(_)) {
            self.consumed.retain(|code| *code != key.keycode);
        }
        action
    }

    /// 对所有上屏与转发边界统一应用「盘古之白」（中英文/汉字与数字间自动补半角空格），
    /// 并维护 `last_committed_tail` 状态。
    fn apply_auto_space_action(&mut self, action: Action, key: KeyInput) -> Action {
        match action {
            Action::Commit(text) => Action::Commit(self.prepend_auto_space(text)),
            Action::CommitAndContinue(text, rest) => {
                Action::CommitAndContinue(self.prepend_auto_space(text), rest)
            }
            Action::CommitAndForward(text) => {
                let mut out = if text.is_empty() {
                    text
                } else {
                    self.prepend_auto_space(text)
                };
                if key.pressed {
                    self.track_forwarded_key(key, &mut out);
                }
                Action::CommitAndForward(out)
            }
            Action::Forward => {
                if key.pressed {
                    let mut prefix = String::new();
                    self.track_forwarded_key(key, &mut prefix);
                    if !prefix.is_empty() {
                        return Action::CommitAndForward(prefix);
                    }
                }
                Action::Forward
            }
            other => other,
        }
    }

    /// 检查 `last_committed_tail` 与即将提交文本首字符是否处于汉字↔英文/数字边界；
    /// 若开启 `auto_space` 且命中边界则在前端补一个半角空格，并更新末尾字符记录。
    fn prepend_auto_space(&mut self, text: String) -> String {
        if text.is_empty() {
            return text;
        }
        let need_space = self.auto_space
            && self.last_committed_tail.is_some_and(|prev| {
                text.chars()
                    .next()
                    .is_some_and(|next| needs_auto_space(prev, next))
            });
        self.last_committed_tail = text.chars().last();
        if need_space {
            format!(" {text}")
        } else {
            text
        }
    }

    /// 跟踪被原样转发给应用的按键对上下文尾字符的影响；在中文模式下若需要补空格则写入 `prefix`。
    fn track_forwarded_key(&mut self, key: KeyInput, prefix: &mut String) {
        if !key.active || key.shortcut {
            if !key.key.is_modifier() {
                self.last_committed_tail = None;
            }
            return;
        }
        let forwarded_char = match key.key {
            Key::Char(ch) => Some(ch),
            Key::KeypadDigit(d @ 0..=9) => Some((b'0' + d) as char),
            _ => None,
        };
        match forwarded_char {
            Some(ch) if ch.is_ascii_graphic() || ch == ' ' => {
                if self.auto_space
                    && self.mode == Mode::Chinese
                    && self
                        .last_committed_tail
                        .is_some_and(|prev| needs_auto_space(prev, ch))
                {
                    prefix.push(' ');
                }
                self.last_committed_tail = Some(ch);
            }
            _ if !key.key.is_modifier() => {
                self.last_committed_tail = None;
            }
            _ => {}
        }
    }

    /// 按键状态机本体（`on_key` 外面那层负责记账）
    fn decide(&mut self, key: KeyInput) -> Action {
        // 没有输入框在用（焦点在 XWayland 应用、或不支持 text-input 的应用上）时，
        // 键盘抓取仍然在我们手里，所以必须原样转发，绝不能组词吞键
        if !key.active {
            return Action::Forward;
        }

        // ---- 中英文切换：放在最前面，两种模式下都得能用 ----
        //
        // 轻按 Shift：Shift 的按下和抬起之间没按过别的键，才算"轻按"。
        // Shift 自己照旧转发给应用（大写得靠它），只是抬起的时候顺手切个模式。
        // 组词当中切模式的话，打了一半的字母要上屏（见下面 tapped）
        let mut tapped: Option<String> = None;
        if self.toggle.shift_tap {
            if key.key == Key::Shift {
                if key.pressed {
                    self.shift_tap = true;
                } else if std::mem::take(&mut self.shift_tap) {
                    tapped = self.switch_mode();
                }
            } else if key.pressed {
                self.shift_tap = false; // 中间按了别的键 → 是 Shift+A 这种组合，不是轻按
            }
        }

        // Ctrl+空格：切换模式，这个键谁都不给（它是输入法的热键）。
        // 注意必须认准 Ctrl：Alt+空格在很多应用里是窗口菜单
        if key.pressed && self.toggle.ctrl_space && key.ctrl && key.key == Key::SPACE {
            let leftover = self.switch_mode();
            self.eat(key.keycode);
            // 组词当中按了切换键：先把打了一半的字母上屏，别让它们凭空消失
            return match leftover {
                Some(text) => Action::Commit(text),
                None => Action::Swallow,
            };
        }

        // 抬起事件：账本里有的继续吃掉（一次清光，长按会重复记账），
        // 账本里没有的原样转发给应用
        if !key.pressed {
            if self.consumed.contains(&key.keycode) {
                self.consumed.retain(|k| *k != key.keycode);
                return Action::Swallow;
            }
            // 轻按 Shift 切了模式、又有半截拼音：先上屏再放 Shift 抬起过去
            return match tapped {
                Some(text) => Action::CommitAndForward(text),
                None => Action::Forward,
            };
        }

        // 英文模式：什么都不拦。输入法这时候等于不存在，按键全部原样转发 ——
        // 打英文、写代码、按快捷键都不希望被组词吃掉
        if self.mode == Mode::English {
            return Action::Forward;
        }

        // Ctrl/Alt/Super 按着的都是快捷键（Ctrl+A 全选、Ctrl+C 中断、Alt+F 菜单），
        // 一律原样转发。平台前端负责告知 shortcut 标志
        if key.shortcut {
            self.last_quote = None;
            self.after_digit = false;
            if self.predicting() {
                self.dismiss_prediction();
                return Action::CommitAndForward(String::new());
            }
            self.prev_word = None;
            return Action::Forward;
        }

        let composing = !self.buffer.is_empty();
        let predicting = self.predicting();

        // 紧跟在引号后的退格（非组词/非联想）：用户删掉了刚打出的左/右引号，同步回滚开闭状态，
        // 避免删掉 `“` 后再按 `"` 直接蹦出右引号 `”`
        if !composing && !predicting && key.key == Key::Backspace {
            if let Some(kind) = self.last_quote.take() {
                match kind {
                    QuoteKind::Double => self.double_quote_open = !self.double_quote_open,
                    QuoteKind::Single => self.single_quote_open = !self.single_quote_open,
                }
            }
            self.after_digit = false;
            self.prev_word = None;
            return Action::Forward;
        }

        // 只要按了非修饰键，上一键的"刚打完引号"标记就失效（新引号由下面重新写入）；
        // "刚打完数字"标志先取出来供下面的智能小数点/冒号判断使用
        let was_after_digit = self.after_digit;
        if !key.key.is_modifier() {
            self.last_quote = None;
            self.after_digit = false;
        }

        // 数字后的 `.` 和 `:` 在非组词中文模式下保持半角（`3.14`、`0.8.1`、`12:30`）
        if !composing
            && was_after_digit
            && matches!(key.key, Key::Char('.' | ':'))
        {
            if predicting {
                self.dismiss_prediction();
                return Action::CommitAndForward(String::new());
            }
            self.prev_word = None;
            return Action::Forward;
        }

        // 内联快捷计算器：非组词态下按 `=` 进入计算器模式；已在计算器模式时直接接收数字与运算符
        if !composing && self.calculator && key.key == Key::Char('=') {
            if predicting {
                self.dismiss_prediction();
            }
            self.insert_char('=');
            self.eat(key.keycode);
            return self.changed();
        }
        if self.in_calc_mode() {
            let expr_ch = match key.key {
                Key::Char(ch) if calc::is_expr_char(ch) => Some(ch),
                Key::KeypadDigit(d @ 0..=9) => Some((b'0' + d) as char),
                _ => None,
            };
            if let Some(ch) = expr_ch {
                self.insert_char(ch);
                self.eat(key.keycode);
                return self.changed();
            }
        }

        // 快捷特殊符号面板：非组词态下按 `/` 进入符号模式；
        // 已在符号模式时接收字母与路径连接符，转成路径原文（如 `/etc/nixos`）后数字与符号也一并保留
        if !composing && self.quick_symbol && key.key == Key::Char('/') {
            if predicting {
                self.dismiss_prediction();
            }
            self.insert_char('/');
            self.eat(key.keycode);
            return self.changed();
        }
        if self.in_symbol_mode() {
            if symbols::is_path_like(&self.buffer) {
                if key.key != Key::SPACE
                    && key.key.is_printable()
                    && let Key::Char(ch) = key.key
                {
                    self.insert_char(ch);
                    self.eat(key.keycode);
                    return self.changed();
                }
            } else if let Key::Char(ch) = key.key
                && (ch.is_ascii_alphabetic() || symbols::is_path_connector(ch))
            {
                self.insert_char(ch);
                self.eat(key.keycode);
                return self.changed();
            }
        }

        // 能进组词的字符：由当前方案决定（全拼 a-z 且组词中支持 `'` 隔音、微软双拼含 `;`、自定义码表按 alphabet）。
        // 大写有自己的去处，见下面那段；计算器与符号模式由上方分支专门处理
        if !self.in_calc_mode()
            && !self.in_symbol_mode()
            && let Key::Char(ch) = key.key
            && !ch.is_ascii_uppercase()
            && if composing {
                self.scheme.accepts_in_composing(ch.to_ascii_lowercase())
            } else {
                self.scheme.accepts(ch.to_ascii_lowercase())
            }
        {
            self.insert_char(ch);
            self.eat(key.keycode);
            let action = self.changed();
            // 码表方案开启 auto_commit 且达到最大码长、候选唯一（且不是原文兜底）时自动上屏
            if let Some(max_len) = self.scheme.auto_commit_len()
                && self.buffer.chars().count() >= max_len
                && self.pool.len() == 1
                && !self.pool[0].raw
            {
                return self.commit_candidate(key.keycode);
            }
            return action;
        }

        // 组词当中敲了大写字母（Shift+N、Caps Lock）：**不许上屏**。
        // `n` 之后按 Shift+N 不该变成「你N」—— 那半截拼音跟这个 N 一样，
        // 都是用户想打的英文原文。原样并进 buffer，整串不再匹配中文，
        // 空格/回车时原样上屏（nihao 之后按 Shift+A 就是 nihaoA）。
        // 若开启了 `engine.capital_english`，非组词态敲大写字母也直接进入英文原文缓冲（如 `Hello` / `NixOS`）。
        if (composing || self.capital_english)
            && !self.in_calc_mode()
            && !self.in_symbol_mode()
            && let Key::Char(ch) = key.key
            && ch.is_ascii_uppercase()
        {
            if !composing && predicting {
                self.dismiss_prediction();
            }
            self.insert_char(ch);
            self.eat(key.keycode);
            return self.changed();
        }

        // 已经在打英文/代码原文了（buffer 里混进了大写或连接符）：后面敲的字母、数字、符号
        // 也一起并进来 —— 不然它们会被当成"野生字符"插到预编辑前面，
        // 数字更是会被当成选词直接吃掉。空格/回车才收尾
        if !self.in_symbol_mode()
            && self.literal()
            && key.key != Key::SPACE
            && key.key.is_printable()
            && let Key::Char(ch) = key.key
        {
            self.insert_char(ch);
            self.eat(key.keycode);
            return self.changed();
        }

        // 智能区分英文/代码连接符：当前缓冲不像拼音（或已选中英文/原文候选）时，
        // 敲 `- _ . / : @ +` 直接并入原文留在选词框（如 `pliers-ime`、`foo_bar`、`config.toml`、`src/main.rs`），
        // 不触发中文上屏、不转全角标点、也不被翻页键抢走
        if composing
            && let Key::Char(ch) = key.key
            && is_code_connector(ch)
            && self.english_or_code_buffer()
        {
            self.insert_char(ch);
            self.eat(key.keycode);
            return self.changed();
        }

        // 若显式启用了 `[` / `]` 翻页，组词中优先翻页（没在组词时仍按中文标点输出「【】」）
        if composing && self.page_keys.bracket {
            match key.key {
                Key::Char('[') => {
                    self.eat(key.keycode);
                    return self.turn_page(-1);
                }
                Key::Char(']') => {
                    self.eat(key.keycode);
                    return self.turn_page(1);
                }
                _ => {}
            }
        }

        // 以词定字：`[` 取当前选中词的首字、`]` 取尾字（未开启 `[`/`]` 翻页且非原文态时生效；
        // 仅对长度 ≥ 2 的非英文/非原文候选生效，单字或英文词回退为正常标点/转发）
        if composing
            && self.bracket_pick
            && !self.page_keys.bracket
            && !self.literal()
            && matches!(key.key, Key::Char('[' | ']'))
            && let Some(action) = self.commit_bracket_char(key.keycode, key.key == Key::Char('['))
        {
            return action;
        }

        // 中文标点：中文模式下 `,` `.` `?` 这些直接打成全角，`"` / `'` 成对交替输出左右引号。
        // 组词当中还要先把候选上屏（`nihao,` → 「你好，」），一步到位 ——
        // 走的是 commit_string，不用转发原键，所以应用收到的一定是全角那个
        if self.chinese_punctuation
            && !self.in_calc_mode()
            && let Key::Char(ch) = key.key
            && let Some(punctuation) = self.map_chinese_punctuation(ch)
        {
            self.eat(key.keycode);
            let word = if composing {
                self.take_whole()
            } else {
                self.clear_composing();
                String::new()
            };
            // 组词中直接打逗号/顿号（如 `jintian,` → 「今天，」）属于句内停顿，保留上文衔接；
            // 联想状态下按标点或遇到句末标点则清掉上文
            if !composing || !matches!(punctuation, "，" | "、") {
                self.prev_word = None;
            }
            return Action::Commit(format!("{word}{punctuation}"));
        }

        match key.key {
            // 空格：把选中的候选交给应用（nihao → 你好）；没在组词就当普通空格
            Key::SPACE if composing || predicting => self.commit_candidate(key.keycode),

            // 回车：把还没转换的内容原样提交，不把回车交给应用
            //（否则表单会被顺手提交掉）
            Key::Enter if composing => {
                self.eat(key.keycode);
                let text = std::mem::take(&mut self.buffer);
                self.abandon();
                self.prev_word = None;
                Action::Commit(text) // 账本不动：回车自己的抬起还得吃掉
            }

            // Esc：取消这次组词/退掉联想，这个键谁也不给（否则会顺手退出全屏、关掉弹窗）
            Key::Escape if composing || predicting => {
                self.eat(key.keycode);
                self.abandon();
                self.prev_word = None;
                Action::UpdatePreedit(Preedit::default())
            }

            // Del：当编码光标位于编码中间时向后删编码字符；光标在末尾时重置当前候选权重/删用户自造词
            Key::Delete if composing || predicting => {
                self.eat(key.keycode);
                if composing && self.delete_char_forward() {
                    self.changed()
                } else {
                    self.forget()
                }
            }

            // 退格：删除编码光标左侧一个字符（候选列表跟着重算，选中回到第一个）
            Key::Backspace if composing => {
                self.eat(key.keycode);
                self.backspace_char();
                self.changed()
            }

            // ← / →：按 `engine.left_right` 决定是移动编码光标（默认）还是左右逐个选词
            Key::Left if composing => {
                self.eat(key.keycode);
                match self.left_right {
                    LeftRightMode::Cursor => {
                        self.edit_cursor = self.edit_cursor.saturating_sub(1);
                        Action::UpdatePreedit(self.preedit())
                    }
                    LeftRightMode::Candidate => self.step(-1),
                }
            }
            Key::Right if composing => {
                self.eat(key.keycode);
                match self.left_right {
                    LeftRightMode::Cursor => {
                        let len = self.buffer.chars().count();
                        self.edit_cursor = (self.edit_cursor + 1).min(len);
                        Action::UpdatePreedit(self.preedit())
                    }
                    LeftRightMode::Candidate => self.step(1),
                }
            }
            Key::Home if composing => {
                self.eat(key.keycode);
                self.edit_cursor = 0;
                Action::UpdatePreedit(self.preedit())
            }
            Key::End if composing => {
                self.eat(key.keycode);
                self.edit_cursor = self.buffer.chars().count();
                Action::UpdatePreedit(self.preedit())
            }

            // Tab / Shift+Tab：`page_keys` 包含 `tab` 且多页时整页翻页；否则逐个切换候选
            Key::Tab if composing || predicting => {
                self.eat(key.keycode);
                if self.page_keys.tab && self.pool.len() > self.limit {
                    self.turn_page(1)
                } else {
                    self.step(1)
                }
            }
            Key::BackTab if composing || predicting => {
                self.eat(key.keycode);
                if self.page_keys.tab && self.pool.len() > self.limit {
                    self.turn_page(-1)
                } else {
                    self.step(-1)
                }
            }

            // ↑ / ↓：`page_keys` 包含 `arrows` 时整页翻页；未包含时改为上下逐个切换候选（适合竖排布局）
            Key::Up if composing => {
                self.eat(key.keycode);
                if self.page_keys.arrows {
                    self.turn_page(-1)
                } else {
                    self.step(-1)
                }
            }
            Key::Down if composing => {
                self.eat(key.keycode);
                if self.page_keys.arrows {
                    self.turn_page(1)
                } else {
                    self.step(1)
                }
            }
            Key::PageUp if (composing || predicting) && self.page_keys.page => {
                self.eat(key.keycode);
                self.turn_page(-1)
            }
            Key::PageDown if (composing || predicting) && self.page_keys.page => {
                self.eat(key.keycode);
                self.turn_page(1)
            }
            Key::Char('-') if (composing || predicting) && self.page_keys.minus_equal => {
                self.eat(key.keycode);
                self.turn_page(-1)
            }
            Key::Char('=') if (composing || predicting) && self.page_keys.minus_equal => {
                self.eat(key.keycode);
                self.turn_page(1)
            }
            Key::Char(',') if composing && self.page_keys.comma_period => {
                self.eat(key.keycode);
                self.turn_page(-1)
            }
            Key::Char('.') if composing && self.page_keys.comma_period => {
                self.eat(key.keycode);
                self.turn_page(1)
            }

            // 数字 1-9（主键盘和小键盘）：直接选第几个候选上屏
            //（拼音里的数字没法组词，吃掉不亏；计算器模式下数字已由上方分支吃进表达式）
            k if (composing || predicting) && !self.in_calc_mode() && k.selection_digit().is_some() => {
                let index = k.selection_digit().unwrap();
                // 数字选的是**这一页**的第几个：超出一页（`limit`）或者这一页没那么多个，
                // 组词中就吞掉；联想状态下按到空位就收掉联想把数字放给应用
                if index < self.limit && self.pool.get(self.page_start() + index).is_some() {
                    self.eat(key.keycode);
                    self.cursor = self.page_start() + index;
                    self.commit_candidate(key.keycode)
                } else if composing {
                    self.eat(key.keycode);
                    Action::Swallow
                } else {
                    self.dismiss_prediction();
                    Action::CommitAndForward(String::new())
                }
            }

            // 组词当中敲了别的字符（/ ; ' [ ] 0 ! ? 之类，以及大写字母 A-Z；
            // `,` `.` `-` `=` 被翻页占了）：先把选中的候选上屏，再把字符交给应用。
            // 顺序反了的话，符号会插在还没上屏的拼音前面 —— nihao, 会变成 ",你好"
            k if composing && k.is_printable() => {
                let text = self.take_whole();
                self.prev_word = None;
                Action::CommitAndForward(text)
            }

            // 联想状态下敲了别的键：修饰键放行，其余键退掉联想并把按键放给应用
            k if predicting => {
                if k.is_modifier() {
                    Action::Forward
                } else {
                    self.dismiss_prediction();
                    Action::CommitAndForward(String::new())
                }
            }

            // 其他按键（F1、Home、非组词态下的数字等）都交给应用
            k => {
                if !k.is_modifier() {
                    self.prev_word = None;
                    if matches!(k, Key::Char('0'..='9') | Key::KeypadDigit(_)) {
                        self.after_digit = true;
                    }
                }
                Action::Forward
            }
        }
    }

    /// 缓冲内容变了：候选列表跟着变，选中回到第一个。
    /// 打字过程中新出现的候选才是你要的，停在旧的行上没意义
    fn changed(&mut self) -> Action {
        self.cursor = 0;
        if self.buffer.is_empty() {
            // 删光了：这次输入不算数了
            self.forget_picks();
        }
        self.refresh_pool();
        Action::UpdatePreedit(self.preedit())
    }

    /// 选中项上下走一格（绕圈）
    fn step(&mut self, delta: i32) -> Action {
        if self.pool.is_empty() {
            return Action::Forward;
        }
        // 在池子里挪游标，绕圈。挪出这一页就会自动翻页（页是算出来的，不是存下来的）
        let count = self.pool.len() as i32;
        self.cursor = (self.cursor as i32 + delta).rem_euclid(count) as usize;
        Action::UpdatePreedit(self.preedit())
    }

    /// 整页翻页（绕圈，落在新一页第 1 项，方便直接按空格或数字键 1–9 选词）
    fn turn_page(&mut self, delta_pages: i32) -> Action {
        if self.pool.is_empty() {
            return Action::Forward;
        }
        let pages = self.pool.len().div_ceil(self.limit) as i32;
        let next_page = (self.page() as i32 + delta_pages).rem_euclid(pages) as usize;
        self.cursor = (next_page * self.limit).min(self.pool.len().saturating_sub(1));
        Action::UpdatePreedit(self.preedit())
    }

    /// 上屏当前选中的候选（可能只吃掉前面一段：`nihaoma` 选「你好」还剩 `ma`）
    fn commit_candidate(&mut self, keycode: u32) -> Action {
        self.eat(keycode);
        let picked = self.take_word();
        match picked {
            // 整串都吃掉了：这次组词结束
            Picked::Whole(text) => Action::Commit(text),
            // 只吃了一部分：上屏之后接着显示剩下的拼音和候选
            Picked::Part { text, rest } => Action::CommitAndContinue(text, rest),
        }
    }

    /// 以词定字：从当前选中的多字中文词中取首字（`pick_first = true`）或尾字（`false`）上屏。
    /// 若当前候选为单字、英文或原文兜底，返回 `None` 交由后续标点/转发逻辑处理。
    fn commit_bracket_char(&mut self, keycode: u32, pick_first: bool) -> Option<Action> {
        let candidate = self
            .pool
            .get(self.cursor)
            .or_else(|| self.pool.first())
            .cloned()?;
        if candidate.raw || candidate.english || candidate.predicted {
            return None;
        }
        let mut chars = candidate.text.chars();
        let first_simp = chars.next()?;
        let last_simp = chars.next_back()?; // 至少 2 个字才会是 Some
        let picked_simp = if pick_first { first_simp } else { last_simp }.to_string();
        // 繁体模式下先对整词做上下文简繁转换，再取首/尾字（保证一简多繁准确，如「後面」取尾得「面」、「頭髮」取尾得「髮」）
        let display_word = self.format_output(&candidate.text, false);
        let picked_out = {
            let mut dc = display_word.chars();
            match (dc.next(), dc.next_back()) {
                (Some(f), Some(l)) => if pick_first { f } else { l }.to_string(),
                _ => self.format_output(&picked_simp, false),
            }
        };

        self.eat(keycode);
        let consumed = candidate.consumed.min(self.buffer.chars().count());
        let rest: String = self.buffer.chars().skip(consumed).collect();
        let eaten: String = self.buffer.chars().take(consumed).collect();

        // 以词定字不增加原多字词权重，仅在分段拼句时记下简体单字，并更新上文为简体单字
        self.record_pick(&eaten, &picked_simp);
        self.prev_word = if self.sensitive {
            None
        } else {
            Some(picked_simp)
        };

        if rest.is_empty() {
            self.clear_composing();
            self.remember_phrase();
            let predict_key = self.prev_word.clone();
            if let Some(prev) = predict_key.as_deref()
                && self.load_predictions(prev)
            {
                Some(Action::CommitAndContinue(picked_out, self.preedit()))
            } else {
                Some(Action::Commit(picked_out))
            }
        } else {
            self.buffer = rest;
            self.edit_cursor = self.buffer.chars().count();
            self.cursor = 0;
            self.refresh_pool();
            Some(Action::CommitAndContinue(picked_out, self.preedit()))
        }
    }

    /// 结束这次组词，交出"该上屏的东西"：选中的候选；一个候选都没有
    ///（打的是词库里没有的东西，比如 `aaaa`）就用原始拼音 —— 不能交空串，
    /// 那样用户打的字就凭空消失了。挑中的词顺手记一笔词频
    fn take_word(&mut self) -> Picked {
        let Some(candidate) = self
            .pool
            .get(self.cursor)
            .or_else(|| self.pool.first())
            .cloned()
        else {
            // 一个候选都没有：原始拼音整串上屏
            let raw = std::mem::take(&mut self.buffer);
            self.clear_composing();
            self.prev_word = None;
            return Picked::Whole(raw);
        };

        let consumed = candidate.consumed.min(self.buffer.chars().count());
        let rest: String = self.buffer.chars().skip(consumed).collect();
        let eaten: String = self.buffer.chars().take(consumed).collect();

        // 原文兜底只是一个"显示出来的东西"，不是用户挑的词：
        // 记进词频反而会让下次打同一个错串时它排得更前
        if !candidate.raw {
            if !candidate.predicted {
                self.record_pick(&eaten, &candidate.text);
            }
            self.note_pick_candidate(&candidate);
        } else {
            self.prev_word = None;
        }

        let output_text = self.format_output(&candidate.text, candidate.english);
        if rest.is_empty() {
            self.clear_composing();
            self.remember_phrase();
            let predict_key = self.prev_word.clone();
            if !candidate.raw
                && let Some(prev) = predict_key.as_deref()
                && self.load_predictions(prev)
            {
                Picked::Part {
                    text: output_text,
                    rest: self.preedit(),
                }
            } else {
                Picked::Whole(output_text)
            }
        } else {
            // 剩下的接着组词：候选按剩下的那截重新查
            self.buffer = rest;
            self.edit_cursor = self.buffer.chars().count();
            self.cursor = 0;
            self.refresh_pool();
            Picked::Part {
                text: output_text,
                rest: self.preedit(),
            }
        }
    }

    /// Del：删掉选中的候选 —— **只删"自己拼出来的"**（`user_phrase` 里的）。
    ///
    /// 词库里原本就有的词、以及整句候选拼出来的词，都不动（回一句"删不了"）：
    /// 词库是导入出来的，那是别人整理的数据。
    ///
    /// 删的时候做三件事：
    /// 1. `user_phrase` 里那一行真删掉；
    /// 2. 清掉"我用过它"的偏好（`user_word`）；
    /// 3. 记进黑名单（`user_hidden`）—— 不然整句候选会立刻把同一个词拼回来，看着像没删掉。
    ///
    /// 删完把候选列表**重新显示出来**（选中回到第一个）：删没删掉一眼就能看见，
    /// 也不用担心"接着按 Del 又把下一个删了"
    fn forget(&mut self) -> Action {
        let Some(candidate) = self.pool.get(self.cursor).cloned() else {
            // 组词当中 Del 一律吃掉，**绝不转发**：不然它会漏给应用，
            // 在终端里就是一串 `^[[3~`（Del 的转义序列）
            return Action::Notice("无可删候选".to_string());
        };
        let text = candidate.text.clone();
        // 英文词库词：绝不删除或拉黑，仅清掉个人调频与上文搭配，恢复词库默认权重
        if candidate.english {
            let canonical = text.to_ascii_lowercase();
            let mut cleared = false;
            for key in [text.as_str(), canonical.as_str()] {
                match self.dict.forget_boost(key) {
                    Ok(removed) => cleared |= removed,
                    Err(e) => eprintln!("pliers: 清偏好失败：{e}"),
                }
            }
            if let Some(prev) = self.prev_word.as_deref() {
                match self.dict.forget_bigram(prev, &text) {
                    Ok(removed) => cleared |= removed,
                    Err(e) => eprintln!("pliers: 删相邻词失败：{e}"),
                }
            }
            if !cleared {
                return Action::Notice(format!("词库词「{text}」无调频，删不了"));
            }
            self.refresh_pool();
            self.cursor = 0;
            return Action::UpdatePreedit(self.preedit());
        }
        if candidate.predicted {
            if let Some(prev) = self.prev_word.clone() {
                let removed_personal = match self.dict.forget_bigram(&prev, &text) {
                    Ok(removed) => removed,
                    Err(e) => {
                        eprintln!("pliers: 删相邻词失败：{e}");
                        false
                    }
                };
                let hide_key = format!("#predict:{prev}");
                if removed_personal {
                    // 删掉该词下最后一条个人搭配时顺手屏蔽静态兜底，免得立刻又蹦出一堆静态词
                    if self.dict.next_words(&prev, 1).is_empty()
                        && let Err(e) = self.dict.hide(&hide_key, "*")
                    {
                        eprintln!("pliers: 记联想黑名单失败：{e}");
                    }
                } else if let Err(e) = self.dict.hide(&hide_key, &text) {
                    eprintln!("pliers: 记联想黑名单失败：{e}");
                }
                self.clear_composing();
                if !self.load_predictions(&prev) {
                    self.prev_word = None;
                }
            } else {
                self.clear_composing();
            }
            return Action::UpdatePreedit(self.preedit());
        }
        if candidate.raw {
            return Action::Notice("无可删候选".to_string());
        }
        // 用户自己分段拼出来记住的词/句（user_phrase）：直接删掉用户记忆并清调频，不写黑名单
        if candidate.learned {
            if let Err(e) = self.dict.forget_phrase(&self.buffer, &text) {
                eprintln!("pliers: 删整句失败：{e}");
            }
            let res = match candidate.code.as_deref() {
                Some(code) => self.dict.forget_boost_for(code, &text),
                None => self.dict.forget_boost(&text),
            };
            if let Err(e) = res {
                eprintln!("pliers: 清偏好失败：{e}");
            }
            if let Some(prev) = self.prev_word.as_deref()
                && let Err(e) = self.dict.forget_bigram(prev, &text)
            {
                eprintln!("pliers: 删相邻词失败：{e}");
            }
            self.refresh_pool();
            self.cursor = 0;
            return Action::UpdatePreedit(self.preedit());
        }
        if candidate.from_dict {
            // 词库词绝不删除或拉黑：仅清掉个人调频、上文 bigram（以及同键自造句记录），
            // 立刻重排恢复词库默认权重
            let mut cleared = false;
            let res = match candidate.code.as_deref() {
                Some(code) => self.dict.forget_boost_for(code, &text),
                None => self.dict.forget_boost(&text),
            };
            match res {
                Ok(removed) => cleared |= removed,
                Err(e) => eprintln!("pliers: 清偏好失败：{e}"),
            }
            if let Some(prev) = self.prev_word.as_deref() {
                match self.dict.forget_bigram(prev, &text) {
                    Ok(removed) => cleared |= removed,
                    Err(e) => eprintln!("pliers: 删相邻词失败：{e}"),
                }
            }
            match self.dict.forget_phrase(&self.buffer, &text) {
                Ok(removed) => cleared |= removed,
                Err(e) => eprintln!("pliers: 删整句失败：{e}"),
            }
            if !cleared {
                return Action::Notice(format!("词库词「{text}」无调频，删不了"));
            }
            self.refresh_pool();
            self.cursor = 0;
            return Action::UpdatePreedit(self.preedit());
        }

        // 非词库整句候选：不拉黑，仅清掉个人调频与内部词段 bigram，恢复默认权重排序
        let mut cleared = false;
        let res = match candidate.code.as_deref() {
            Some(code) => self.dict.forget_boost_for(code, &text),
            None => self.dict.forget_boost(&text),
        };
        match res {
            Ok(removed) => cleared |= removed,
            Err(e) => eprintln!("pliers: 清偏好失败：{e}"),
        }
        match self.dict.forget_phrase(&self.buffer, &text) {
            Ok(removed) => cleared |= removed,
            Err(e) => eprintln!("pliers: 删整句失败：{e}"),
        }
        if let Some(prev) = self.prev_word.as_deref() {
            let head = candidate.segments.first().map_or(text.as_str(), String::as_str);
            match self.dict.forget_bigram(prev, head) {
                Ok(removed) => cleared |= removed,
                Err(e) => eprintln!("pliers: 删相邻词失败：{e}"),
            }
        }
        for pair in candidate.segments.windows(2) {
            match self.dict.forget_bigram(&pair[0], &pair[1]) {
                Ok(removed) => cleared |= removed,
                Err(e) => eprintln!("pliers: 删相邻词失败：{e}"),
            }
        }
        if !cleared {
            return Action::Notice(format!("「{text}」已是默认权重"));
        }

        // 列表按新的库重排，选中回到第一个，然后**把候选框贴回来**
        self.refresh_pool();
        self.cursor = 0;
        Action::UpdatePreedit(self.preedit())
    }

    /// 把**整串**收掉再上屏：符号、大写字母走这条路时不能留半截拼音在预编辑里
    ///（那个符号已经先发给应用了）。选中的候选要是只吃了一段，就退而求其次挑
    /// 池子里第一个"整串候选"，一个都没有就原样上屏
    fn take_whole(&mut self) -> String {
        let chars = self.buffer.chars().count();
        let picked = self
            .pool
            .get(self.cursor)
            .filter(|candidate| candidate.consumed >= chars)
            .or_else(|| {
                self.pool
                    .iter()
                    .find(|candidate| candidate.consumed >= chars)
            })
            .cloned();
        match picked {
            Some(candidate) => {
                if !candidate.raw {
                    self.note_pick_candidate(&candidate);
                } else {
                    self.prev_word = None;
                }
                let out = self.format_output(&candidate.text, candidate.english);
                self.abandon();
                out
            }
            None => {
                let raw = std::mem::take(&mut self.buffer);
                self.abandon();
                raw
            }
        }
    }

    /// 记住"用户在这串键上挑过哪些段"：整串拼完（候选都上屏了）就存进词库，
    /// 下次敲同一串键直接把这句话给他
    fn record_pick(&mut self, eaten: &str, text: &str) {
        self.picked_keys.push_str(eaten);
        self.picked_text.push_str(text);
        self.picked_parts += 1;
    }

    /// 这次输入结束了：段数够多就记下来（只挑了一段的话词库里本来就有，记了也是噪音）。
    /// 隐私模式或敏感输入框内绝不落盘
    fn remember_phrase(&mut self) {
        if self.learning()
            && self.picked_parts >= 2
            && !self.picked_keys.is_empty()
            && !self.picked_text.is_empty()
            && let Err(e) = self.dict.note_phrase(&self.picked_keys, &self.picked_text)
        {
            eprintln!("pliers: 记整句失败：{e}");
        }
        self.forget_picks();
    }

    fn forget_picks(&mut self) {
        self.picked_keys.clear();
        self.picked_text.clear();
        self.picked_parts = 0;
    }

    /// 放弃这次组词，但把"打了一半的原始字母"交出来（调用方负责上屏）。
    /// 返回 None 表示刚才没在组词。切模式、失焦时用来救场
    pub fn take_raw(&mut self) -> Option<String> {
        let text = std::mem::take(&mut self.buffer);
        self.abandon();
        (!text.is_empty()).then_some(text)
    }

    /// 用户挑了一个候选：记用户词频；如果是整句候选，同步学习内部相邻词段 bigram，
    /// 并把上文记忆更新为最后一个词段（而不是整句），保持跨句衔接连贯性。
    /// 若处于隐私模式或敏感输入框内，跳过所有写库操作；敏感输入框下也不留存 `prev_word`
    fn note_pick_candidate(&mut self, candidate: &Candidate) {
        let word = candidate.text.as_str();
        let can_learn = self.learning();
        let prev_owned = self.prev_word.clone();
        if can_learn {
            self.dict.with_user_tx(|| {
                let res = match candidate.code.as_deref() {
                    Some(code) => self.dict.note_used_for(code, word),
                    None => self.dict.note_used(word),
                };
                if let Err(e) = res {
                    eprintln!("pliers: 记用户词频失败：{e}");
                }
                if candidate.segments.len() >= 2 {
                    if let Some(prev) = prev_owned.as_deref()
                        && let Err(e) = self.dict.note_bigram(prev, &candidate.segments[0])
                    {
                        eprintln!("pliers: 记相邻词失败：{e}");
                    }
                    for pair in candidate.segments.windows(2) {
                        if let Err(e) = self.dict.note_bigram(&pair[0], &pair[1]) {
                            eprintln!("pliers: 记相邻词失败：{e}");
                        }
                    }
                } else if let Some(prev) = prev_owned.as_deref()
                    && let Err(e) = self.dict.note_bigram(prev, word)
                {
                    eprintln!("pliers: 记相邻词失败：{e}");
                }
            });
        }
        if candidate.segments.len() >= 2 {
            self.prev_word = if self.sensitive {
                None
            } else {
                candidate
                    .segments
                    .last()
                    .filter(|s| !s.is_empty())
                    .cloned()
            };
        } else {
            self.prev_word = if self.sensitive {
                None
            } else {
                (!word.is_empty()).then(|| word.to_string())
            };
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DateTimeKind {
    Time,
    DateTime,
    Date(i32),
    Weekday,
    Timestamp,
    Iso,
    Uuid,
}

fn format_dynamic_datetime(kind: DateTimeKind, dt: dict::LocalDateTime) -> Vec<String> {
    match kind {
        DateTimeKind::Time => vec![
            format!("{:02}:{:02}:{:02}", dt.hour, dt.minute, dt.second),
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
            ),
        ],
        DateTimeKind::DateTime => vec![
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
            ),
            format!("{:02}:{:02}", dt.hour, dt.minute),
        ],
        DateTimeKind::Date(_) => vec![
            format!("{:04}-{:02}-{:02}", dt.year, dt.month, dt.day),
            format!("{}年{}月{}日", dt.year, dt.month, dt.day),
        ],
        DateTimeKind::Weekday => {
            let w = dt.weekday_zh();
            vec![format!("星期{w}"), format!("周{w}")]
        }
        DateTimeKind::Timestamp => vec![dt.unix_secs.to_string()],
        DateTimeKind::Iso => vec![dt.iso8601()],
        DateTimeKind::Uuid => vec![snippets::generate_uuid_v4()],
    }
}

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
        let chinese = ["一", "二", "三"].map(|w| Candidate::whole(w, "a")).to_vec();
        assert_eq!(texts(&mix(english, chinese)), ["a", "一", "二", "三"]);
        let only = ["一", "二"].map(|w| Candidate::whole(w, "a")).to_vec();
        assert_eq!(texts(&mix(Vec::new(), only)), ["一", "二"]);
    }
}

#[cfg(test)]
mod tests {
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
            assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("NixOS".into()));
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
        assert_eq!(ime.preedit().candidates[0], "你好", "{:?}", ime.preedit().candidates);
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
        assert!(engine.dict.hidden("nihaoma").is_empty(), "不向黑名单写入屏蔽记录");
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
        assert_eq!(cands[0], "是吗", "高频自然整句应压过权重 52 的冷门词：{cands:?}");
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
        assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好吗".into()));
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
        assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Commit("你好吗".into()));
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
        let dict = Dict::open_with_packs(None, &[base_db.clone(), emoji_db.clone()], &user_path)
            .unwrap();
        let scheme = FullPinyin::new(dict.syllables(), true);
        let mut engine = Engine::new(dict, Box::new(scheme), Settings::default());

        type_letters(&mut engine, "zan");
        assert_eq!(engine.preedit().candidates[0], "赞");
        assert!(engine.preedit().candidates.contains(&"👍".to_string()));
        engine.on_key(key(KEY_ESCAPE));

        for (word, emoji) in [("ok", "👌"), ("fire", "🔥"), ("rocket", "🚀"), ("bug", "🐛")] {
            type_letters(&mut engine, word);
            assert_eq!(engine.preedit().candidates[0], word, "{:?}", engine.preedit().candidates);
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
        assert!(flypy_engine.preedit().candidates.contains(&"👍".to_string()));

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
        assert_eq!(cands[2].len(), 19, "第 3 位应为 YYYY-MM-DD HH:MM:SS：{cands:?}");
        // 选中次位时间上屏不应写入 user_word
        assert_eq!(
            engine.on_key(KeyInput::press(Key::Char('2'))),
            Action::Commit(cands[1].clone())
        );
        assert!(engine.dict.boosts(std::slice::from_ref(&cands[1])).is_empty());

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
        assert_eq!(
            engine.on_key(key(b',' as u32)),
            Action::Commit("，".into())
        );
        type_letters(&mut engine, "hello");
        assert_eq!(
            engine.on_key(key(KEY_SPACE)),
            Action::Commit("hello".into())
        );
        // 手动敲空格后接中文：绝不加双空格
        assert_eq!(engine.on_key(key(KEY_SPACE)), Action::Forward);
        type_letters(&mut engine, "nihao");
        assert_eq!(
            engine.on_key(key(KEY_SPACE)),
            Action::Commit("你好".into())
        );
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
        assert_eq!(
            engine.on_key(key(KEY_SPACE)),
            Action::Commit("4608".into())
        );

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
        assert_eq!((vertical_nav.preedit().page, vertical_nav.preedit().selected), (0, 1));
        vertical_nav.on_key(key(KEY_TAB));
        assert_eq!((vertical_nav.preedit().page, vertical_nav.preedit().selected), (0, 2));
        vertical_nav.on_key(key(KEY_UP));
        assert_eq!((vertical_nav.preedit().page, vertical_nav.preedit().selected), (0, 1));
        vertical_nav.on_key(key(KEY_PAGE_DOWN));
        assert_eq!((vertical_nav.preedit().page, vertical_nav.preedit().selected), (1, 0));
    }
}
