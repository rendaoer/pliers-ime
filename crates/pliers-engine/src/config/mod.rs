//! 配置文件：输入法的"功能"都在这里定义，改行为不用改代码。
//!
//! 放在 `~/.config/pliers/config.toml`（也认 `$XDG_CONFIG_HOME` 和 `$PLIERS_CONFIG`），
//! 没有这个文件就用默认值跑。模板就是同目录的 `config.example.toml`
//! （`pliers --init-config` 会把它写到那个路径）。
//!
//! ```toml
//! [scheme]
//! kind = "full-pinyin"          # full-pinyin | double-pinyin | wubi
//!
//! [dict]
//! path = "~/.local/share/pliers/pinyin.db"
//! max_candidates = 7
//! ```

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::dict::Result;
use crate::skin::{self, ColorOverrides, PopupLayout};
use crate::snippets::SnippetValue;
use crate::{LeftRightMode, Mode};

mod builder;
mod edit;
mod paths;

pub use edit::{config_is_read_only, write_setting};
pub use paths::{
    config_path, default_aux_path, default_dict_path, default_english_path, default_packs_dir,
    default_snippets_path, default_user_path, default_wubi_path, expand,
};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub scheme: SchemeConfig,
    #[serde(default)]
    pub dict: DictConfig,
    #[serde(default)]
    pub engine: EngineConfig,
    #[serde(default)]
    pub english: EnglishConfig,
    /// 候选框主题外观
    #[serde(default)]
    pub popup: PopupConfig,
    /// 内联自定义短语（`[snippets]` 段，如 `mail = "a@b.com"`、`todo = "TODO({date}): "`）；
    /// 与独立文件 `~/.config/pliers/snippets.toml` 合并生效，内联项优先
    #[serde(default)]
    pub snippets: BTreeMap<String, SnippetValue>,
    /// 上一次用过的双拼键位（`pliers set scheme.kind double-pinyin` 切回来时接着用）。
    /// `serde(skip)`：这只是运行期的记忆，配置文件里没这一项
    #[serde(skip)]
    pub last_double_pinyin: Option<(String, BTreeMap<String, String>)>,
}

/// 英文候选（打英文单词时的补全：`hel` + 空格 → `hello`）—— 见 [`crate::english`]
#[derive(Debug, Clone, Deserialize)]
pub struct EnglishConfig {
    /// 要不要给英文候选。关掉就只有中文候选，打英文得整串打完
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 词表库（SQLite：一张 `english(word, weight)` 表）。默认就是上面那个数据目录里的
    /// `english.db`，可以用 `pliers fetch english` 单独更新到新版本
    #[serde(default = "default_english")]
    pub path: String,
    /// 自己**额外**加的词（一行一个）：排在上面的词表前面
    /// （项目名、内部术语、词表里没有的怪词放这儿）。空 = 不加
    #[serde(default)]
    pub extra: String,
    /// 启用的英文分类词包列表（如 `["en-os", "en-dev", "en-ai", "en-acronyms"]`）；
    /// 为空时自动加载 `packs/english/` 下全部已安装词包
    #[serde(default)]
    pub packs: Vec<String>,
    /// 一次最多给几个英文候选
    #[serde(default = "default_english_limit")]
    pub limit: usize,
}

impl Default for EnglishConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            path: default_english(),
            extra: String::new(),
            packs: Vec::new(),
            limit: default_english_limit(),
        }
    }
}

fn default_english() -> String {
    default_english_path().to_string_lossy().into_owned()
}

fn default_english_limit() -> usize {
    5
}

/// 候选框主题选项列表（`auto` 跟随系统 + 7 套内置主题）
pub const POPUP_THEMES: &[&str] = &[
    "auto",
    "light",
    "dark",
    "catppuccin-mocha",
    "catppuccin-latte",
    "nord",
    "tokyo-night",
    "gruvbox-dark",
];

/// 候选框主题与皮肤配置
#[derive(Debug, Clone, Deserialize)]
pub struct PopupConfig {
    /// 主题名或自定义皮肤名/路径（默认 `auto`：默认浅色 `light`，系统切深色自动切 `dark`）
    #[serde(default = "default_popup_theme")]
    pub theme: String,
    /// `theme = "auto"` 时系统处于浅色偏好时使用的主题/皮肤名（留空默认 `light`）
    #[serde(default)]
    pub theme_light: Option<String>,
    /// `theme = "auto"` 时系统处于深色偏好时使用的主题/皮肤名（留空默认 `dark`）
    #[serde(default)]
    pub theme_dark: Option<String>,
    /// 可选：排列方向覆盖（`horizontal` 横排 | `vertical` 竖排）
    #[serde(default)]
    pub layout: Option<PopupLayout>,
    /// 可选：字体家族名或字体文件路径（覆盖自动查找；优先级低于 PLIERS_FONT）
    #[serde(default)]
    pub font: Option<String>,
    /// 可选：候选字号（逻辑像素，默认 19）
    #[serde(default)]
    pub font_size: Option<f32>,
    /// 可选：序号/页码字号（默认 12）
    #[serde(default)]
    pub index_size: Option<f32>,
    /// 可选：外框圆角（默认 10）
    #[serde(default)]
    pub radius: Option<f32>,
    /// 可选：选中项高亮块圆角（默认 7）
    #[serde(default)]
    pub item_radius: Option<f32>,
    /// 可选：描边粗细（默认 1，0 为无边框）
    #[serde(default)]
    pub border_width: Option<f32>,
    /// 可选：外框内边距（默认 10）
    #[serde(default)]
    pub padding: Option<f32>,
    /// 可选：单个候选左右留白（默认 10）
    #[serde(default)]
    pub item_padding: Option<f32>,
    /// 可选：候选间距（默认 6）
    #[serde(default)]
    pub gap: Option<f32>,
    /// 可选：是否在候选框顶部显示编码栏（竖排推荐开启）
    #[serde(default)]
    pub show_preedit: Option<bool>,
    /// 可选：开启编码栏时，双拼模式是否在编码旁显示解码后的全拼提示（默认关闭）
    #[serde(default)]
    pub preedit_pinyin: Option<bool>,
    /// 可选：是否绘制候选框柔和底部阴影（默认关闭）
    #[serde(default)]
    pub shadow: Option<bool>,
    /// 可选：内联配色覆盖（叠加在 `theme` 之上）
    #[serde(default)]
    pub colors: ColorOverrides,
}

impl Default for PopupConfig {
    fn default() -> Self {
        Self {
            theme: default_popup_theme(),
            theme_light: None,
            theme_dark: None,
            layout: None,
            font: None,
            font_size: None,
            index_size: None,
            radius: None,
            item_radius: None,
            border_width: None,
            padding: None,
            item_padding: None,
            gap: None,
            show_preedit: None,
            preedit_pinyin: None,
            shadow: None,
            colors: ColorOverrides::default(),
        }
    }
}

fn default_popup_theme() -> String {
    skin::THEME_AUTO.to_string()
}

/// 引擎行为：中英文怎么切之类
#[derive(Debug, Clone, Deserialize)]
pub struct EngineConfig {
    /// 中英文切换键，可以写多个：`"ctrl+space"`、`"shift"`、`"lshift"`、`"rshift"`。空数组 = 不要切换键
    #[serde(default = "default_toggle_keys")]
    pub toggle_keys: Vec<String>,
    /// 轻按 Shift 切中英文的最大按住时长（毫秒，默认 300；0 表示不限时），防止按住犹豫后误切
    #[serde(default = "default_shift_tap_ms")]
    pub shift_tap_ms: u64,
    /// 在 URL 栏 / 邮箱框 / 数字框 / 终端等声明了标准 `content_purpose` 的输入框自动临时切英文
    #[serde(default = "default_true")]
    pub auto_english_purpose: bool,
    /// 候选框整页翻页键，默认 `["arrows", "page"]`（↑/↓、PageUp/PageDown 翻页；Tab 默认逐个选词，释放 `-` `=` 与 `[` `]`）；
    /// 可选：`"arrows"`（↑/↓，关闭后改为上下逐个选词）、`"page"`（PageUp/PageDown）、
    /// `"tab"`（Tab/Shift+Tab 整页翻页，默认关闭即逐个选词）、`"minus_equal"`（-/=）、
    /// `"bracket"`（[/]）、`"comma_period"`（,/.，关中文标点时生效）
    #[serde(default = "default_page_keys")]
    pub page_keys: Vec<String>,
    /// 组词中 `←` / `→` 方向键的行为：`"cursor"`（编码内光标编辑，默认）| `"candidate"`（左右逐个选词）
    #[serde(default)]
    pub left_right: LeftRightMode,
    /// 启动时用哪种模式：`"chinese"` / `"english"`
    #[serde(default)]
    pub start_mode: Mode,
    /// 切换时在光标处弹一下「中」/「英」
    #[serde(default = "default_true")]
    pub indicator: bool,
    /// 中文标点：中文模式下把 `,` `.` `?` 这些打成全角 `，` `。` `？`
    #[serde(default = "default_true")]
    pub chinese_punctuation: bool,
    /// 上屏后联想下一个词（按用户之前打过的相邻词推荐），默认关
    #[serde(default)]
    pub predict: bool,
    /// 记录个人词频、自造句与相邻词搭配到 `user.db`；设为 `false` 即进入隐私模式（只读不写）
    #[serde(default = "default_true")]
    pub learn: bool,
    /// 以词定字：组词中按 `[` 取当前选中词的首字、按 `]` 取尾字（未开启 `[`/`]` 翻页时生效）
    #[serde(default = "default_true")]
    pub bracket_pick: bool,
    /// 组词中按 `;` 快选第 2 候选、按 `'` 快选第 3 候选（小鹤/自然码双拼强烈推荐；默认关）
    #[serde(default)]
    pub quick_pick: bool,
    /// 开启反引号 `` ` `` 引导的辅助码单字过滤（如 `ni` + `` `r `` 筛出「你」；默认关）
    #[serde(default)]
    pub aux_code: bool,
    /// 可选外部辅助码表文件路径（留空默认尝试加载 `~/.config/pliers/aux.txt` 并叠加内置高频表）
    #[serde(default)]
    pub aux_table: String,
    /// 自定义短语文件（TOML 格式，留空则默认自动加载 `~/.config/pliers/snippets.toml`）
    #[serde(default)]
    pub snippets: String,
    /// 中英文自动加空格（盘古之白）：在连续提交的汉字与 ASCII 字母/数字之间自动补半角空格
    #[serde(default)]
    pub auto_space: bool,
    /// 内联快捷计算器与中文金额大写：非组词态输入 `=` 进入表达式求值模式
    #[serde(default = "default_true")]
    pub calculator: bool,
    /// 快捷特殊符号面板：非组词态输入 `/` 触发箭头/数学/序号/希腊字母等常用符号
    #[serde(default = "default_true")]
    pub quick_symbol: bool,
    /// 繁体中文输出：开启后候选与上屏自动转为繁体（用户词频仍与简体无缝共用）
    #[serde(default)]
    pub traditional: bool,
    /// 首字母大写自动进英文补全：中文模式下非组词态敲大写字母（如 `Hello`、`Rust`、`NixOS`）
    /// 直接进入选词框保留原文并补全英文，避免打出 `H饿了`（默认关，保持 CapsLock 直通）
    #[serde(default)]
    pub capital_english: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            toggle_keys: default_toggle_keys(),
            shift_tap_ms: default_shift_tap_ms(),
            auto_english_purpose: true,
            page_keys: default_page_keys(),
            left_right: LeftRightMode::default(),
            start_mode: Mode::default(),
            indicator: true,
            chinese_punctuation: true,
            predict: false,
            learn: true,
            bracket_pick: true,
            quick_pick: false,
            aux_code: false,
            aux_table: String::new(),
            snippets: String::new(),
            auto_space: false,
            calculator: true,
            quick_symbol: true,
            traditional: false,
            capital_english: false,
        }
    }
}

fn default_toggle_keys() -> Vec<String> {
    vec!["ctrl+space".to_string()]
}

fn default_shift_tap_ms() -> u64 {
    300
}

fn default_page_keys() -> Vec<String> {
    vec!["arrows".to_string(), "page".to_string()]
}

fn default_true() -> bool {
    true
}

/// 用哪套输入方案。`kind` 决定后面跟哪些字段
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SchemeConfig {
    /// 全拼：`nihao` + 空格 → 你好
    FullPinyin {
        /// 要不要"整句"候选：库里没有整词时按词拼一句（`nihaoma` → 你好吗）
        #[serde(default = "default_sentence")]
        sentence: bool,
        /// 可选模糊音规则（如 `["zh=z", "ch=c", "sh=s", "in=ing"]`）
        #[serde(default)]
        fuzzy: Vec<String>,
        /// 是否启用常见全拼拼写纠错（如 `gn→ng`、`mg→ng`、相邻字母误颠倒 `nihoa→nihao`，默认开启）
        #[serde(default = "default_true")]
        typo_correct: bool,
    },
    /// 双拼：两键一个音节
    DoublePinyin {
        /// 预设键位：`natural`(自然码) / `flypy`(小鹤) / `mspy`(微软双拼) /
        /// `none`（空表，全靠下面的 `keys` 自己填）
        #[serde(default = "default_layout")]
        layout: String,
        /// 自定义键位。写在预设**之上**：改一个键就只写那一个；
        /// `layout = "none"` 时这就是全部键位。
        /// 键名 `zh`/`ch`/`sh` 是声母，别的都当韵母
        #[serde(default)]
        keys: BTreeMap<String, String>,
        /// 同全拼：要不要整句候选
        #[serde(default = "default_sentence")]
        sentence: bool,
        /// 可选模糊音规则（双向互通，如 `["zh=z", "ch=c", "sh=s", "in=ing"]`）
        #[serde(default)]
        fuzzy: Vec<String>,
        /// 是否启用双拼相邻键误颠倒纠错（如小鹤 `nich` → `nihc` → 你好，默认开启）
        #[serde(default = "default_true")]
        typo_correct: bool,
    },
    /// 五笔（以及郑码、仓颉这类"键本身就是码"的码表方案）
    ///
    /// 配置里写 `kind = "wubi"`；郑码/仓颉也走这条，只是把 `name` 换成词库里那套码表的名字。
    /// 老配置里写的 `kind = "table"` 一样认（alias）。
    #[serde(alias = "table")]
    Wubi {
        /// 词库里 `word.scheme` 用哪个名字（导入时 `--table-scheme` 指定的那个）。
        /// 默认就是 "wubi"：`kind = "wubi"` 一行就够
        #[serde(default = "default_wubi_name")]
        name: String,
        /// 可选自定义编码字符集（默认 a-z）
        #[serde(default)]
        alphabet: Option<String>,
        /// 可选最大码长（例如五笔 4）
        #[serde(default)]
        max_code_len: Option<usize>,
        /// 达到最大码长且唯一候选时自动上屏
        #[serde(default)]
        auto_commit: bool,
        /// 是否前缀补全（默认 true）
        #[serde(default = "default_true")]
        prefix_match: bool,
        /// 可选覆盖码表文件路径（支持 `.db` 或纯文本 `.txt`/`.tsv`）
        #[serde(default)]
        dict: Option<String>,
    },
    /// 独立自定义输入方案文件（`~/.config/pliers/schemes/<name>.toml` 或任意路径）
    Custom {
        /// 方案名（不含 `.toml`）或完整文件路径
        #[serde(default)]
        name: String,
    },
}

impl Default for SchemeConfig {
    fn default() -> Self {
        Self::FullPinyin {
            sentence: true,
            fuzzy: Vec::new(),
            typo_correct: true,
        }
    }
}

fn default_layout() -> String {
    "natural".to_string()
}

fn default_sentence() -> bool {
    true
}

fn default_wubi_name() -> String {
    "wubi".to_string()
}

#[derive(Debug, Clone, Deserialize)]
pub struct DictConfig {
    /// 拼音词库文件（`pliers-dict --rime` 导出来的那个 SQLite）
    #[serde(default = "default_dict")]
    pub path: String,
    /// 码表库文件（五笔/郑码/仓颉，`pliers-dict --table` 导出来的那个 SQLite）。
    /// 跟拼音词库**分开一个文件**：重导/重下拼音词库不会碰到它，反过来也一样
    #[serde(default = "default_wubi")]
    pub wubi_path: String,
    /// 用户数据文件（选过的词、自己拼的句子、拉黑的词）。
    /// 跟词库**分开存**：换词库不会丢它。两种库共用这一份（记的是"你选过哪个词"）
    #[serde(default = "default_user")]
    pub user_path: String,
    /// 分类词包根目录（默认 `~/.local/share/pliers/packs`）
    #[serde(default = "default_packs")]
    pub packs_dir: String,
    /// 启用的中文分类词包列表（如 `["cn-base", "cn-ext"]`）；
    /// 为空时默认自动加载主词库 `pinyin.db` 及 `packs/pinyin/` 下全部已安装词包
    #[serde(default)]
    pub packs: Vec<String>,
    /// 候选框一页显示几个
    #[serde(default = "default_max_candidates")]
    pub max_candidates: usize,
    /// 一次准备多少个候选 —— 翻页能翻多深就靠它
    #[serde(default = "default_pool_size")]
    pub pool_size: usize,
}

impl Default for DictConfig {
    fn default() -> Self {
        Self {
            path: default_dict(),
            wubi_path: default_wubi(),
            user_path: default_user(),
            packs_dir: default_packs(),
            packs: Vec::new(),
            max_candidates: default_max_candidates(),
            pool_size: default_pool_size(),
        }
    }
}

fn default_packs() -> String {
    default_packs_dir().to_string_lossy().into_owned()
}

fn default_dict() -> String {
    default_dict_path().to_string_lossy().into_owned()
}

fn default_wubi() -> String {
    default_wubi_path().to_string_lossy().into_owned()
}

fn default_user() -> String {
    default_user_path().to_string_lossy().into_owned()
}

fn default_max_candidates() -> usize {
    7
}

fn default_pool_size() -> usize {
    90
}

impl Config {
    /// 找配置文件并读进来。没有配置文件是正常的 —— 用默认值
    pub fn load() -> Result<Self> {
        let path = config_path();
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("读不了配置文件 {}：{e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("配置文件 {} 有问题：{e}", path.display()).into())
    }

    /// 解析一段 TOML（配置文件的正文）
    pub fn parse(text: &str) -> Result<Self> {
        Ok(toml::from_str(text)?)
    }
}

/// 一份带注释的配置模板。
///
/// 就是 `crates/pliers-engine/config.example.toml` 那个文件本身 ——
/// 直接嵌进来，免得"代码里一份、仓库里一份"两边写着写着就不一样了。
/// `pliers --init-config` 会把它写到 [`config_path`]。
pub const EXAMPLE: &str = include_str!("../../config.example.toml");

#[cfg(test)]
mod tests;
