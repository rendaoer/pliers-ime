//! 引擎公开类型（模式、快捷键、设置、预编辑快照、候选词、动作）与中文标点/盘古之白辅助。

use crate::snippets;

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
    /// 是否启用任意轻按 Shift 切换（左右任一启用时均为 `true`，保持兼容）
    pub shift_tap: bool,
    /// 允许轻按左 Shift 切换
    pub shift_left: bool,
    /// 允许轻按右 Shift 切换
    pub shift_right: bool,
}

impl Default for ToggleKeys {
    fn default() -> Self {
        // 默认只开 Ctrl+空格：Shift 太容易误触了，想要的人自己开
        Self {
            ctrl_space: true,
            shift_tap: false,
            shift_left: false,
            shift_right: false,
        }
    }
}

impl ToggleKeys {
    /// 解析配置里的写法。写空数组就是不想要切换键
    pub fn parse(keys: &[String]) -> Result<Self, String> {
        let mut parsed = ToggleKeys {
            ctrl_space: false,
            shift_tap: false,
            shift_left: false,
            shift_right: false,
        };
        for key in keys {
            match key.trim().to_ascii_lowercase().as_str() {
                "ctrl+space" => parsed.ctrl_space = true,
                "shift" => {
                    parsed.shift_tap = true;
                    parsed.shift_left = true;
                    parsed.shift_right = true;
                }
                "lshift" | "shift_l" | "left_shift" => {
                    parsed.shift_tap = true;
                    parsed.shift_left = true;
                }
                "rshift" | "shift_r" | "right_shift" => {
                    parsed.shift_tap = true;
                    parsed.shift_right = true;
                }
                other => {
                    return Err(format!(
                        "不认识的切换键 {other:?}：可以写 \"ctrl+space\"、\"shift\"、\"lshift\" 或 \"rshift\"，不想要切换键就写空数组"
                    ));
                }
            }
        }
        Ok(parsed)
    }

    pub fn enabled(&self) -> bool {
        self.ctrl_space || self.shift_tap
    }

    /// 该按键是否命中当前配置的轻按 Shift 切换规则
    pub fn matches_shift(&self, key: crate::Key) -> bool {
        if !self.shift_tap {
            return false;
        }
        let any_side = !self.shift_left && !self.shift_right;
        match key {
            crate::Key::Shift => true,
            crate::Key::ShiftLeft => any_side || self.shift_left,
            crate::Key::ShiftRight => any_side || self.shift_right,
            _ => false,
        }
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
pub(crate) fn is_code_connector(ch: char) -> bool {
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
pub(crate) fn needs_auto_space(prev: char, next: char) -> bool {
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
    /// 快选第 2/3 候选：组词中按 `;` 直接上屏第 2 候选、`'` 直接上屏第 3 候选
    ///（微软双拼占 `;`、全拼占 `'` 时自动让步给输入方案；非组词态仍正常输出标点）
    pub quick_pick: bool,
    /// 启用反引号 `` ` `` 引导的辅助码（形码）过滤（如 `ni` + `` `r `` 直接置顶「你」）
    pub aux_code: bool,
    /// 辅助码映射表（开启 `aux_code` 时使用）
    pub aux_table: crate::aux::AuxTable,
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
    /// 轻按 Shift 切中英文的最大按住时长（毫秒，默认 300；0 表示不限制）
    pub shift_tap_ms: u64,
    /// 遇到 URL / Email / Number / Terminal 等标准输入框时自动临时切英文
    pub auto_english_purpose: bool,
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
            quick_pick: false,
            aux_code: false,
            aux_table: crate::aux::AuxTable::default(),
            snippets: snippets::Snippets::default(),
            auto_space: false,
            calculator: true,
            quick_symbol: true,
            traditional: false,
            capital_english: false,
            pool: 90,
            toggle_keys: ToggleKeys::default(),
            shift_tap_ms: 300,
            auto_english_purpose: true,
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
pub(crate) fn chinese_punctuation(ch: char) -> Option<&'static str> {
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
    /// 候选框顶部编码栏的格式化展示串（如双拼按音节分组 `ni hc ma`；None 时回退 `text`）
    pub display_text: Option<String>,
    /// 编码编辑光标在 `display_text` 中的 UTF-8 字节偏移
    pub display_cursor_byte: Option<usize>,
    /// 可选解码拼音提示（如双拼 `nihc` → `"ni hao"`，由 `popup.preedit_pinyin` 控制显示）
    pub pinyin_hint: Option<String>,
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
    /// 选中后不上屏文本，而是将预编辑缓冲替换为该字符串并重新展开候选（用于 `/` 分类下钻菜单）
    pub expand_buffer: Option<String>,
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
            expand_buffer: None,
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
            expand_buffer: None,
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
            expand_buffer: None,
        }
    }

    /// 标记为分类下钻候选：选中后把缓冲替换为 `buffer` 并刷新候选，不直接上屏
    pub fn with_expand(mut self, buffer: impl Into<String>) -> Self {
        self.expand_buffer = Some(buffer.into());
        self.raw = true;
        self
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
pub(crate) enum Picked {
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
