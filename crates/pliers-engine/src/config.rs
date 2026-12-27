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
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::custom_scheme::{self, CustomSchemeFile};
use crate::dict::{Dict, Result};
use crate::scheme::{CodeTable, DoublePinyin, FullPinyin, FuzzyRules, Layout, Scheme, TableOptions};
use crate::skin::{self, ColorOverrides, PopupLayout, ResolvedSkin, SystemColorScheme};
use crate::snippets::{SnippetValue, Snippets};
use crate::{LeftRightMode, Mode, PageKeys, Settings, ToggleKeys};

/// 默认配置文件路径（找不到就用内置默认值）
pub fn config_path() -> PathBuf {
    if let Some(path) = std::env::var_os("PLIERS_CONFIG") {
        return PathBuf::from(path);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    base.join("pliers").join("config.toml")
}

/// 默认自定义短语文件路径（`~/.config/pliers/snippets.toml`，紧挨 `config.toml`）
pub fn default_snippets_path() -> PathBuf {
    config_path()
        .parent()
        .map(|dir| dir.join("snippets.toml"))
        .unwrap_or_else(|| PathBuf::from("snippets.toml"))
}

/// 默认词库路径（拼音）。跟 `wubi.db` / `english.db` 一个命名法：
/// 一个库一个文件，文件名就是它的种类
pub fn default_dict_path() -> PathBuf {
    data_dir().join("pinyin.db")
}

/// 默认的**码表库**路径（五笔/郑码/仓颉）。它跟拼音词库**分开一个文件**：
/// 码跟拼音不是一回事，各建各的、各换各的 —— 重导拼音词库不会再抹掉五笔
pub fn default_wubi_path() -> PathBuf {
    data_dir().join("wubi.db")
}

/// 默认的**用户数据**路径。跟词库放在同一个目录，但是**两个文件** ——
/// 词库是派生物（重新下载/重建会整个换掉），用户数据是你自己的
pub fn default_user_path() -> PathBuf {
    data_dir().join("user.db")
}

/// 默认的**英文词表**库路径。它也是个独立文件：可以单独更新（`pliers fetch english`），
/// 换词库、重装输入法都不影响它
pub fn default_english_path() -> PathBuf {
    data_dir().join("english.db")
}

/// 默认的**分类词包目录**（`~/.local/share/pliers/packs/`，下分 `pinyin/` 与 `english/`）
pub fn default_packs_dir() -> PathBuf {
    data_dir().join("packs")
}

fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local").join("share"))
        .join("pliers")
}

/// 这几个环境变量里第一个有值的（给"新名字 + 老名字"用）
fn env_path(names: &[&str]) -> Option<PathBuf> {
    names.iter().find_map(std::env::var_os).map(PathBuf::from)
}

/// 改过名的库过渡：拼音词库以前叫 `dict.db`，现在跟 `wubi.db` / `english.db` 对齐叫
/// `pinyin.db`。**只在新名字那份还没有的时候**把老的改名过来 —— 派生文件，改名不丢东西，
/// 连 `-wal` / 下载到一半的 `.part` / sha256 小抄一起搬（小抄搬过去，`pliers update`
/// 才不会觉得"这份没小抄"又白下 27 MB）。只做一次，之后自然不再触发。
///
/// 改不动（只读文件系统之类）就继续用老名字那份 —— 能用最重要
fn adopt_legacy_name(path: PathBuf) -> PathBuf {
    if path.exists() || path.file_name() != Some(std::ffi::OsStr::new("pinyin.db")) {
        return path;
    }
    let legacy = path.with_file_name("dict.db");
    if !legacy.exists() {
        return path;
    }
    let moved = std::fs::rename(&legacy, &path).is_ok();
    for suffix in ["-wal", "-shm", ".part", ".asset-sha256"] {
        let from = PathBuf::from(format!("{}{suffix}", legacy.display()));
        if from.exists() {
            let _ = std::fs::rename(&from, PathBuf::from(format!("{}{suffix}", path.display())));
        }
    }
    if moved { path } else { legacy }
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 把路径里的 `~` 展开（TOML 里写 `~/.local/...` 比写死 /home/xxx 舒服）
pub fn expand(path: &str) -> PathBuf {
    expand_with_home(path, &home())
}

/// [`expand`] 的本体：家目录显式传进来，测试就不用去改全局的 `HOME`
///（`cargo test` 是多线程跑的，改环境变量会跟别的测试打架）
fn expand_with_home(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(path),
    }
}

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
    /// 托盘图标/右键菜单的界面偏好
    #[serde(default)]
    pub tray: TrayConfig,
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
    /// 可选：内联配色覆盖（叠加在 `theme` 之上）
    #[serde(default)]
    pub colors: ColorOverrides,
}

impl Default for PopupConfig {
    fn default() -> Self {
        Self {
            theme: default_popup_theme(),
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
            colors: ColorOverrides::default(),
        }
    }
}

fn default_popup_theme() -> String {
    skin::THEME_AUTO.to_string()
}

/// 托盘图标/右键菜单的界面偏好
#[derive(Debug, Clone, Deserialize)]
pub struct TrayConfig {
    /// 右键菜单样式：
    /// `"grouped"` = 分组子菜单（好看；但 Noctalia 的子菜单没有"返回上一级"）
    /// `"flat"` = 一层平铺（好翻；菜单会长一些）
    #[serde(default = "default_tray_menu")]
    pub menu: String,
}

impl Default for TrayConfig {
    fn default() -> Self {
        Self {
            menu: default_tray_menu(),
        }
    }
}

fn default_tray_menu() -> String {
    "grouped".to_string()
}

/// 引擎行为：中英文怎么切之类
#[derive(Debug, Clone, Deserialize)]
pub struct EngineConfig {
    /// 中英文切换键，可以写多个：`"ctrl+space"`、`"shift"`。空数组 = 不要切换键
    #[serde(default = "default_toggle_keys")]
    pub toggle_keys: Vec<String>,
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
            page_keys: default_page_keys(),
            left_right: LeftRightMode::default(),
            start_mode: Mode::default(),
            indicator: true,
            chinese_punctuation: true,
            predict: false,
            learn: true,
            bracket_pick: true,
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

    /// 拼音词库文件路径（展开过 `~`）。
    /// `PLIERS_PINYIN` 环境变量优先级最高 —— 临时换个库看看效果时很方便
    ///（以前叫 `PLIERS_DICT`，还认）
    pub fn dict_path(&self) -> PathBuf {
        let path = match env_path(&["PLIERS_PINYIN", "PLIERS_DICT"]) {
            Some(path) => path,
            None => expand(&self.dict.path),
        };
        adopt_legacy_name(path)
    }

    /// 码表库文件路径（`PLIERS_WUBI` 优先，跟词库一个规矩）
    pub fn wubi_path(&self) -> PathBuf {
        match std::env::var_os("PLIERS_WUBI") {
            Some(path) => PathBuf::from(path),
            None => expand(&self.dict.wubi_path),
        }
    }

    /// 解析最终候选框皮肤（合并内置主题 + 皮肤文件 + `[popup]` 内联覆盖，默认浅色基准）
    pub fn resolve_skin(&self) -> std::result::Result<ResolvedSkin, String> {
        skin::resolve(&self.popup)
    }

    /// 结合当前系统配色偏好解析最终候选框皮肤
    pub fn resolve_skin_for(
        &self,
        system: SystemColorScheme,
    ) -> std::result::Result<ResolvedSkin, String> {
        skin::resolve_with_system(&self.popup, system)
    }

    /// 自定义短语文件路径（优先 `[engine] snippets`，留空则默认 `~/.config/pliers/snippets.toml`）
    pub fn snippets_path(&self) -> PathBuf {
        let trimmed = self.engine.snippets.trim();
        if trimmed.is_empty() {
            default_snippets_path()
        } else {
            expand(trimmed)
        }
    }

    /// 需要热监听的所有路径：`config.toml`、`snippets.toml`、词库与分类词包目录/文件、
    /// 自定义皮肤文件与自定义方案文件（刻意不含 `user.db`，避免每次选词触发重载）。
    pub fn watched_paths(&self) -> Vec<PathBuf> {
        let mut paths = vec![
            config_path(),
            self.snippets_path(),
            self.active_dict_path(),
            self.english_path(),
            self.packs_dir().join(crate::packs::PackKind::Pinyin.as_str()),
            self.packs_dir().join(crate::packs::PackKind::English.as_str()),
        ];
        paths.extend(self.active_pinyin_packs());
        paths.extend(self.active_english_packs());
        if let Ok(resolved) = self.resolve_skin()
            && let Some(skin_path) = resolved.source_path
        {
            paths.push(skin_path);
        }
        if let SchemeConfig::Custom { name } = &self.scheme
            && !name.trim().is_empty()
        {
            let scheme_path = custom_scheme::scheme_file_path(name);
            if let Ok((file, path)) = custom_scheme::load(name) {
                if let Some(dict_path) = file.resolve_dict_path(&path)
                    && !custom_scheme::is_sqlite_path(&dict_path)
                {
                    paths.push(dict_path);
                }
                paths.push(path);
            } else {
                paths.push(scheme_path);
            }
        }
        paths
    }

    /// **现在这套方案**该开哪个库：码表方案开码表库，自定义方案按其 `dict` 决定，拼音那几套开拼音词库
    pub fn active_dict_path(&self) -> PathBuf {
        match &self.scheme {
            SchemeConfig::Wubi { dict: Some(d), .. } if !d.trim().is_empty() => expand(d),
            SchemeConfig::Wubi { .. } => self.wubi_path(),
            SchemeConfig::Custom { name } => {
                if let Ok((file, path)) = custom_scheme::load(name) {
                    if let Some(dict) = file.resolve_dict_path(&path) {
                        return dict;
                    }
                    if file.kind == "table" || file.kind == "wubi" {
                        return self.wubi_path();
                    }
                }
                self.dict_path()
            }
            _ => self.dict_path(),
        }
    }

    /// 用户数据文件路径（展开过 `~`）。`PLIERS_USER_DB` 优先级最高，跟词库一个规矩
    pub fn user_path(&self) -> PathBuf {
        match std::env::var_os("PLIERS_USER_DB") {
            Some(path) => PathBuf::from(path),
            None => expand(&self.dict.user_path),
        }
    }

    /// 分类词包根目录（展开过 `~`）。`PLIERS_PACKS_DIR` 优先级最高
    pub fn packs_dir(&self) -> PathBuf {
        match std::env::var_os("PLIERS_PACKS_DIR") {
            Some(path) => PathBuf::from(path),
            None => expand(&self.dict.packs_dir),
        }
    }

    /// 当前启用的中文分类词包路径列表
    pub fn active_pinyin_packs(&self) -> Vec<PathBuf> {
        crate::packs::active_pack_paths(
            &self.packs_dir(),
            crate::packs::PackKind::Pinyin,
            &self.dict.packs,
        )
    }

    /// 当前启用的英文分类词包路径列表
    pub fn active_english_packs(&self) -> Vec<PathBuf> {
        crate::packs::active_pack_paths(
            &self.packs_dir(),
            crate::packs::PackKind::English,
            &self.english.packs,
        )
    }

    /// 英文词表文件路径（`PLIERS_ENGLISH` 优先，跟词库/用户数据一个规矩）
    pub fn english_path(&self) -> PathBuf {
        match std::env::var_os("PLIERS_ENGLISH") {
            Some(path) => PathBuf::from(path),
            None => expand(&self.english.path),
        }
    }

    /// 按配置造一套输入方案
    pub fn build_scheme(&self, dict: &Dict) -> Result<Box<dyn Scheme>> {
        let syllables = dict.syllables();
        Ok(match &self.scheme {
            SchemeConfig::FullPinyin { sentence, fuzzy } => {
                let rules = FuzzyRules::parse(fuzzy)?;
                Box::new(FullPinyin::new(syllables, *sentence).with_fuzzy(rules))
            }
            SchemeConfig::DoublePinyin {
                layout,
                keys,
                sentence,
            } => build_double_pinyin(layout, keys, *sentence, None, syllables)?,
            SchemeConfig::Wubi {
                name,
                alphabet,
                max_code_len,
                auto_commit,
                prefix_match,
                dict: custom_dict,
            } => {
                let mut memory_entries = Vec::new();
                if let Some(raw) = custom_dict
                    && !raw.trim().is_empty()
                {
                    let p = expand(raw);
                    if !custom_scheme::is_sqlite_path(&p) {
                        memory_entries = custom_scheme::load_text_table(&p)?;
                    }
                }
                Box::new(CodeTable::with_options(
                    name,
                    TableOptions {
                        label: Some(name.clone()),
                        alphabet: alphabet.clone(),
                        prefix_match: *prefix_match,
                        max_code_len: *max_code_len,
                        auto_commit: *auto_commit,
                        allow_english: false,
                        memory_entries,
                    },
                ))
            }
            SchemeConfig::Custom { name } => {
                let (file, path) = custom_scheme::load(name)?;
                build_custom_scheme(&file, &path, name, syllables)?
            }
        })
    }

    /// 合成引擎设置：候选个数在 `[dict]` 里，切换键在 `[engine]` 里，英文候选在 `[english]` 里
    pub fn settings(&self) -> Result<Settings> {
        Ok(Settings {
            limit: self.dict.max_candidates,
            pool: self.dict.pool_size,
            chinese_punctuation: self.engine.chinese_punctuation,
            predict: self.engine.predict,
            learn: self.engine.learn,
            bracket_pick: self.engine.bracket_pick,
            snippets: Snippets::load(Some(&self.snippets_path()), &self.snippets),
            auto_space: self.engine.auto_space,
            calculator: self.engine.calculator,
            quick_symbol: self.engine.quick_symbol,
            traditional: self.engine.traditional,
            capital_english: self.engine.capital_english,
            toggle_keys: ToggleKeys::parse(&self.engine.toggle_keys)?,
            page_keys: PageKeys::parse(&self.engine.page_keys)?,
            left_right: self.engine.left_right,
            start_mode: self.engine.start_mode,
            indicator: self.engine.indicator,
            english: self.english.enabled,
            english_path: (!self.english.path.is_empty()).then(|| self.english_path()),
            english_extra: (!self.english.extra.is_empty()).then(|| expand(&self.english.extra)),
            english_packs: self.active_english_packs(),
            english_limit: self.english.limit,
        })
    }

    /// 打开词库（+ 用户数据）+ 建好方案，一步到位。
    ///
    /// 纯内联/纯文本自定义方案无需任何 `.db` 文件，直接以内存空库 + `user.db` 启动。
    pub fn build_engine_parts(&self) -> Result<(Dict, Box<dyn Scheme>)> {
        self.build_engine_parts_with_user_path(&self.user_path())
    }

    /// 同 [`Config::build_engine_parts`]，但显式指定用户数据文件路径
    ///（供 `pliers lookup` 等只读试打工具挂载临时副本，避免写脏真实 `user.db`）。
    pub fn build_engine_parts_with_user_path(
        &self,
        user_path: &Path,
    ) -> Result<(Dict, Box<dyn Scheme>)> {
        match &self.scheme {
            SchemeConfig::Custom { name } => {
                if name.trim().is_empty() {
                    return Err("自定义方案缺少名称（请设置 scheme.name，例如 `pliers scheme use <名字>`）".into());
                }
                let (file, path) = custom_scheme::load(name)?;
                if file.is_standalone_table(&path) {
                    let dict = Dict::open_user_only(user_path)?;
                    let scheme = build_custom_scheme(&file, &path, name, dict.syllables())?;
                    return Ok((dict, scheme));
                }
                let db_path = match file.resolve_dict_path(&path) {
                    Some(p) => p,
                    None if file.kind == "table" || file.kind == "wubi" => self.wubi_path(),
                    None => self.dict_path(),
                };
                if !db_path.exists() {
                    return Err(format!(
                        "自定义方案 {:?} 需要的词库不存在：{}\n\
                         请检查方案文件 {} 里的 `dict` 字段，或先构建/下载对应词库",
                        file.effective_label(name),
                        db_path.display(),
                        path.display()
                    )
                    .into());
                }
                let dict = Dict::open(&db_path, user_path)?;
                let scheme = build_custom_scheme(&file, &path, name, dict.syllables())?;
                return Ok((dict, scheme));
            }
            SchemeConfig::Wubi {
                dict: Some(raw), ..
            } if !raw.trim().is_empty() && !custom_scheme::is_sqlite_path(&expand(raw)) => {
                let dict = Dict::open_user_only(user_path)?;
                let scheme = self.build_scheme(&dict)?;
                return Ok((dict, scheme));
            }
            _ => {}
        }

        let path = self.active_dict_path();
        let is_pinyin_scheme = matches!(
            self.scheme,
            SchemeConfig::FullPinyin { .. } | SchemeConfig::DoublePinyin { .. }
        );
        if is_pinyin_scheme {
            let pinyin_packs = self.active_pinyin_packs();
            let primary = if crate::packs::has_standalone_base_pack(&pinyin_packs) {
                None
            } else if path.exists() {
                Some(path.as_path())
            } else {
                None
            };
            if primary.is_some() || !pinyin_packs.is_empty() {
                let dict = Dict::open_with_packs(primary, &pinyin_packs, user_path)?;
                let scheme = self.build_scheme(&dict)?;
                return Ok((dict, scheme));
            }
        }
        if !path.exists() {
            return Err(match &self.scheme {
                SchemeConfig::Wubi { .. } => format!(
                    "码表库不存在：{}\n\
                     装一份（用你自己的码表，每行 `词<TAB>码[<TAB>权重]`）：\n\
                     \x20 pliers dict build wubi <码表.txt>\n\
                     （拼音词库是另一个文件：{}，两者互不影响）",
                    path.display(),
                    self.dict_path().display()
                ),
                _ => format!(
                    "词库不存在：{}\n\
                     装一份（交互式选择分类词包并下载）：\n\
                     \x20 pliers init\n\
                     也可以单独安装词包：pliers dict\n\
                     或本地构建整库：pliers dict build pinyin\n\
                     （五笔这类码表用的是另一个文件：{}）",
                    path.display(),
                    self.wubi_path().display()
                ),
            }
            .into());
        }
        let dict = Dict::open(&path, user_path)?;
        let scheme = self.build_scheme(&dict)?;
        Ok((dict, scheme))
    }

    /// 改一项配置（`pliers set <项> <值>` 用），值是命令行上那一串原文。
    ///
    /// 只认下面这些"能在线改"的项，别的项得改配置文件 + `pliers reload`：
    ///
    /// | 项 | 值 |
    /// | --- | --- |
    /// | `scheme.kind` | `full-pinyin` / `double-pinyin` / `table` |
    /// | `scheme.layout` | `natural` / `flypy` / `mspy` / `none`（双拼键位） |
    /// | `scheme.sentence` | `true` / `false`（整句候选） |
    /// | `scheme.name` | 码表名（`kind = "wubi"` 时用，默认 wubi） |
    /// | `dict.path` | 拼音词库文件 |
    /// | `dict.wubi_path` | 码表库文件（五笔/郑码/仓颉，跟拼音词库分开一个文件） |
    /// | `dict.user_path` | 用户数据文件（选过的词/自己拼的句子/拉黑的词） |
    /// | `dict.max_candidates` | 1–9（数字键选词） |
    /// | `dict.pool_size` | 候选池深度 |
    /// | `engine.toggle_keys` | 逗号分隔，如 `ctrl+space,shift` |
    /// | `engine.start_mode` | `chinese` / `english` |
    /// | `engine.indicator` | `true` / `false` |
    /// | `engine.chinese_punctuation` | `true` / `false`（中文标点） |
    /// | `engine.predict` | `true` / `false`（上屏后联想下一个词，默认关） |
    /// | `english.enabled` | `true` / `false`（英文候选） |
    /// | `english.limit` | 一次最多几个英文候选 |
    /// | `english.path` | 词表文件（默认 `~/.local/share/pliers/english.txt`） |
    /// | `english.extra` | 自己额外加的英文词（排在最前面） |
    /// | `tray.menu` | `grouped`（分组子菜单）/ `flat`（一层平铺） |
    /// | `popup.theme` | `auto`（跟随系统，默认浅色）/ `light` / `dark` / `catppuccin-mocha` / `catppuccin-latte` / `nord` / `tokyo-night` / `gruvbox-dark` |
    ///
    /// 换 `kind` 时会把另一套方案的字段带过去（比如全拼 → 双拼保留原来的键位），
    /// 省得每换一次都要重设一遍。报错信息是给用户看的，所以都说人话
    pub fn set(&mut self, key: &str, value: &str) -> std::result::Result<(), String> {
        let bad = |what: &str| format!("{key} 只认 {what}，给的是 {value:?}");
        match key {
            "scheme.kind" => {
                let sentence = self.sentence();
                // 现在是双拼的话，把它这套键位记下来：切走再切回来不用重设
                if let SchemeConfig::DoublePinyin { layout, keys, .. } = &self.scheme {
                    self.last_double_pinyin = Some((layout.clone(), keys.clone()));
                }
                let (layout, keys) = self
                    .last_double_pinyin
                    .clone()
                    .unwrap_or_else(|| (default_layout(), BTreeMap::new()));
                self.scheme = match value {
                    "full-pinyin" => SchemeConfig::FullPinyin {
                        sentence,
                        fuzzy: match &self.scheme {
                            SchemeConfig::FullPinyin { fuzzy, .. } => fuzzy.clone(),
                            _ => Vec::new(),
                        },
                    },
                    "double-pinyin" => SchemeConfig::DoublePinyin {
                        layout,
                        keys,
                        sentence,
                    },
                    // 五笔（郑码/仓颉也走这条）。老名字 "table" 一样认
                    "wubi" | "table" | "五笔" => {
                        let name = match &self.scheme {
                            SchemeConfig::Wubi { name, .. } => name.clone(),
                            _ => default_wubi_name(),
                        };
                        SchemeConfig::Wubi {
                            name,
                            alphabet: None,
                            max_code_len: None,
                            auto_commit: false,
                            prefix_match: true,
                            dict: None,
                        }
                    }
                    "custom" | "自定义" => {
                        let name = match &self.scheme {
                            SchemeConfig::Custom { name } => name.clone(),
                            SchemeConfig::Wubi { name, .. } => name.clone(),
                            _ => String::new(),
                        };
                        SchemeConfig::Custom { name }
                    }
                    _ => return Err(bad("full-pinyin / double-pinyin / wubi / custom")),
                };
            }
            "scheme.layout" => {
                if Layout::preset(value).is_none() {
                    return Err(bad("natural（自然码）/ flypy（小鹤）/ mspy（微软）/ none"));
                }
                match &mut self.scheme {
                    SchemeConfig::DoublePinyin { layout, keys, .. } => {
                        *layout = value.to_string();
                        let remembered = (layout.clone(), keys.clone());
                        self.last_double_pinyin = Some(remembered);
                    }
                    _ => {
                        return Err(
                            "现在不是双拼方案。先 `pliers set scheme.kind double-pinyin`".into(),
                        );
                    }
                }
            }
            "scheme.sentence" => {
                let flag = parse_bool(value).ok_or_else(|| bad("true / false"))?;
                match &mut self.scheme {
                    SchemeConfig::FullPinyin { sentence, .. }
                    | SchemeConfig::DoublePinyin { sentence, .. } => *sentence = flag,
                    SchemeConfig::Wubi { .. } | SchemeConfig::Custom { .. } => {
                        return Err("当前方案不在主配置中设置整句候选（自定义方案请在方案文件里改）".into());
                    }
                }
            }
            "scheme.fuzzy" => {
                let list: Vec<String> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                FuzzyRules::parse(&list)?;
                match &mut self.scheme {
                    SchemeConfig::FullPinyin { fuzzy, .. } => *fuzzy = list,
                    _ => return Err("scheme.fuzzy 只在全拼（kind = \"full-pinyin\"）里生效".into()),
                }
            }
            "scheme.name" => match &mut self.scheme {
                SchemeConfig::Wubi { name, .. } | SchemeConfig::Custom { name } => {
                    *name = value.to_string();
                }
                _ => {
                    return Err(
                        "scheme.name 只在五笔（kind = \"wubi\"）或自定义方案（kind = \"custom\"）里有意义"
                            .into(),
                    );
                }
            },
            "dict.path" => {
                if value.trim().is_empty() {
                    return Err("词库路径不能是空的".into());
                }
                self.dict.path = value.to_string();
            }
            "dict.wubi_path" => {
                if value.trim().is_empty() {
                    return Err("码表库路径不能是空的".into());
                }
                self.dict.wubi_path = value.to_string();
            }
            "dict.user_path" => {
                if value.trim().is_empty() {
                    return Err("用户数据路径不能是空的（想清空用户数据就删那个文件）".into());
                }
                self.dict.user_path = value.to_string();
            }
            "dict.packs" => {
                self.dict.packs = parse_pack_list(value)?;
            }
            "dict.max_candidates" => {
                let count: usize = value
                    .parse()
                    .map_err(|_| bad("一个 1-9 的数字（数字键 1-9 选词）"))?;
                if !(1..=9).contains(&count) {
                    return Err(bad("1-9 之间的数字（数字键 1-9 选词）"));
                }
                self.dict.max_candidates = count;
            }
            "dict.pool_size" => {
                let size: usize = value.parse().map_err(|_| bad("一个正整数"))?;
                if size < self.dict.max_candidates {
                    return Err(format!(
                        "池子（{size}）得比一页（{}）大，不然翻页翻不动",
                        self.dict.max_candidates
                    ));
                }
                self.dict.pool_size = size;
            }
            "tray.menu" => {
                self.tray.menu = match value {
                    "grouped" | "分组" => "grouped".into(),
                    "flat" | "平铺" => "flat".into(),
                    _ => return Err(bad("grouped（分组）/ flat（平铺）")),
                };
            }
            "popup.theme" => {
                let raw = value.trim();
                let normalized = raw.to_ascii_lowercase();
                if skin::is_auto_theme(raw) {
                    self.popup.theme = skin::THEME_AUTO.to_string();
                } else if POPUP_THEMES.contains(&normalized.as_str()) {
                    self.popup.theme = normalized;
                } else if skin::skin_exists(raw) {
                    // 顺带试解析一遍自定义皮肤，语法错了早拦住
                    let mut preview = self.popup.clone();
                    preview.theme = raw.to_string();
                    skin::resolve(&preview)?;
                    self.popup.theme = raw.to_string();
                } else {
                    return Err(format!(
                        "{key} 找不到皮肤 {value:?}（可选：{}；自定义皮肤放在 {}）",
                        POPUP_THEMES.join(" / "),
                        skin::skins_dir().display()
                    ));
                }
            }
            "popup.layout" => {
                self.popup.layout = Some(PopupLayout::parse(value)?);
            }
            "popup.font" => {
                let trimmed = value.trim();
                self.popup.font = (!trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto"))
                    .then(|| trimmed.to_string());
            }
            "popup.font_size" => {
                let size: f32 = value
                    .parse()
                    .map_err(|_| bad("10–48 之间的数字（逻辑像素）"))?;
                if !(10.0..=48.0).contains(&size) {
                    return Err(bad("10–48 之间的数字（逻辑像素）"));
                }
                self.popup.font_size = Some(size);
            }
            "popup.show_preedit" => {
                self.popup.show_preedit =
                    Some(parse_bool(value).ok_or_else(|| bad("true / false"))?);
            }
            "engine.toggle_keys" => {
                let keys: Vec<String> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .map(str::to_string)
                    .collect();
                ToggleKeys::parse(&keys)?; // 先验一遍，报错信息它写得更清楚
                self.engine.toggle_keys = keys;
            }
            "engine.page_keys" => {
                let keys: Vec<String> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .map(str::to_string)
                    .collect();
                PageKeys::parse(&keys)?;
                self.engine.page_keys = keys;
            }
            "engine.left_right" => {
                self.engine.left_right = LeftRightMode::parse(value)?;
            }
            "engine.start_mode" => {
                self.engine.start_mode = match value {
                    "chinese" | "中" | "中文" => Mode::Chinese,
                    "english" | "英" | "英文" => Mode::English,
                    _ => return Err(bad("chinese / english")),
                };
            }
            "engine.indicator" => {
                self.engine.indicator = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.chinese_punctuation" => {
                self.engine.chinese_punctuation =
                    parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.predict" => {
                self.engine.predict = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.learn" => {
                self.engine.learn = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.bracket_pick" => {
                self.engine.bracket_pick = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.snippets" => {
                self.engine.snippets = value.trim().to_string();
            }
            "engine.auto_space" => {
                self.engine.auto_space = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.calculator" => {
                self.engine.calculator = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.quick_symbol" => {
                self.engine.quick_symbol = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.traditional" => {
                self.engine.traditional = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.capital_english" => {
                self.engine.capital_english =
                    parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "english.enabled" => {
                self.english.enabled = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "english.limit" => {
                let count: usize = value.parse().map_err(|_| bad("一个正整数"))?;
                if count == 0 || count > 9 {
                    return Err(bad("1-9 之间的数字（英文候选一次给几个）"));
                }
                self.english.limit = count;
            }
            "english.path" => {
                if value.trim().is_empty() {
                    return Err("英文词表路径不能是空的（想清掉就删那个文件）".into());
                }
                self.english.path = value.trim().to_string();
            }
            "english.extra" => {
                // 空串是合法的：回到"不加自己的词"
                self.english.extra = value.trim().to_string();
            }
            "english.packs" => {
                self.english.packs = parse_pack_list(value)?;
            }
            other => {
                return Err(format!(
                    "不认识的配置项 {other:?}（能改的：scheme.kind / scheme.layout / \
                     scheme.sentence / scheme.name / dict.path / dict.user_path / \
                     dict.max_candidates / dict.pool_size / engine.toggle_keys / \
                     engine.start_mode / engine.indicator / \
                     engine.chinese_punctuation / engine.predict / english.enabled / english.limit /
                     english.path / english.extra / tray.menu / popup.theme）"
                ));
            }
        }
        Ok(())
    }

    /// 现在这套方案要不要整句候选（换 kind 时把它带过去）
    fn sentence(&self) -> bool {
        match &self.scheme {
            SchemeConfig::FullPinyin { sentence, .. }
            | SchemeConfig::DoublePinyin { sentence, .. } => *sentence,
            SchemeConfig::Wubi { .. } | SchemeConfig::Custom { .. } => false,
        }
    }
}

/// 组装双拼方案并检查韵母完整性
fn parse_pack_list(raw: &str) -> std::result::Result<Vec<String>, String> {
    let mut out = Vec::new();
    for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        crate::packs::validate_id(item).map_err(|e| e.to_string())?;
        if !out.iter().any(|old| old == item) {
            out.push(item.to_string());
        }
    }
    Ok(out)
}

fn build_double_pinyin(
    layout: &str,
    keys: &BTreeMap<String, String>,
    sentence: bool,
    label: Option<String>,
    syllables: &[String],
) -> Result<Box<dyn Scheme>> {
    let base = if layout == "none" {
        Layout::empty()
    } else {
        Layout::preset(layout).ok_or_else(|| {
            format!("不认识的双拼键位 {layout:?}（可选 natural / flypy / mspy / none）")
        })?
    };
    let layout = base.with_keys(keys)?;
    let missing = layout.missing_finals(syllables);
    if !missing.is_empty() {
        let shown: Vec<&str> = missing.iter().take(12).map(String::as_str).collect();
        let more = if missing.len() > shown.len() {
            format!(" 等 {} 个", missing.len())
        } else {
            String::new()
        };
        return Err(format!(
            "这套双拼键位缺韵母：{}{more}（把它们补进 [scheme.keys] 或方案文件的 [keys]，比如 `{} = \"x\"`）",
            shown.join(" "),
            shown.first().copied().unwrap_or("ao")
        )
        .into());
    }
    let mut dp = DoublePinyin::new(layout, syllables, sentence);
    if let Some(label) = label {
        dp = dp.with_label(label);
    }
    Ok(Box::new(dp))
}

/// 从自定义方案文件构造对应的 `Scheme` 实现
fn build_custom_scheme(
    file: &CustomSchemeFile,
    path: &Path,
    fallback_name: &str,
    syllables: &[String],
) -> Result<Box<dyn Scheme>> {
    let label = file.effective_label(fallback_name);
    match file.kind.trim().to_ascii_lowercase().as_str() {
        "table" | "wubi" => {
            let table_name = file
                .table_scheme
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| file.effective_name(fallback_name));
            let mut memory_entries: Vec<(String, String, i64)> = Vec::new();
            // 1. 方案文件里直接内联的 [entries]
            for (code, words) in &file.entries {
                for (rank, word) in words.iter().enumerate() {
                    let weight = (2_000_000i64 - rank as i64 * 1000).max(1);
                    memory_entries.push((code.clone(), word.clone(), weight));
                }
            }
            // 2. 若 dict 指向纯文本码表（非 .db），直接读进内存
            if let Some(dict_path) = file.resolve_dict_path(path)
                && !custom_scheme::is_sqlite_path(&dict_path)
            {
                memory_entries.extend(custom_scheme::load_text_table(&dict_path)?);
            }
            Ok(Box::new(CodeTable::with_options(
                &table_name,
                TableOptions {
                    label: Some(label),
                    alphabet: file.alphabet.clone(),
                    prefix_match: file.prefix_match,
                    max_code_len: file.max_code_len,
                    auto_commit: file.auto_commit,
                    allow_english: file.allow_english,
                    memory_entries,
                },
            )))
        }
        "double-pinyin" => {
            let layout = file.layout.as_deref().unwrap_or("natural");
            build_double_pinyin(layout, &file.keys, file.sentence, Some(label), syllables)
        }
        "full-pinyin" => {
            let rules = FuzzyRules::parse(&file.fuzzy)?;
            Ok(Box::new(
                FullPinyin::new(syllables, file.sentence)
                    .with_fuzzy(rules)
                    .with_label(label),
            ))
        }
        other => Err(format!(
            "自定义方案 {} 的 kind = {other:?} 不受支持（可选：table | double-pinyin | full-pinyin）",
            path.display()
        )
        .into()),
    }
}

/// 命令行上的 true/false（也认 1/0、on/off、yes/no，敲着顺手）
fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "on" | "yes" | "开" => Some(true),
        "false" | "0" | "off" | "no" | "关" => Some(false),
        _ => None,
    }
}

/// 把一项配置**写回配置文件**（`pliers config set` 用）。
///
/// 用 `toml_edit` 而不是"读出结构再整个序列化"：注释、空行、自己排的顺序都留着 ——
/// 手写的配置文件被工具洗一遍是最气人的。写之前先拿 [`Config::set`] 验一遍，
/// 所以不存在"写进去一个跑不起来的配置"
pub fn write_setting(path: &Path, key: &str, value: &str) -> std::result::Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("读不了 {}：{e}", path.display())),
    };

    // 先验值：解析失败 / 值不合法都在这儿拦住
    let mut check = if text.trim().is_empty() {
        Config::default()
    } else {
        Config::parse(&text).map_err(|e| format!("现在的配置文件有问题，先修好它：{e}"))?
    };
    check.set(key, value)?;

    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("现在的配置文件解析不了：{e}"))?;
    let (section, name) = key
        .split_once('.')
        .ok_or_else(|| format!("配置项要写成 `[段].名字`，比如 scheme.kind，给的是 {key:?}"))?;
    if doc.get(section).is_none() {
        doc[section] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    let table = doc[section]
        .as_table_mut()
        .ok_or_else(|| format!("配置文件里的 [{section}] 不是一张表"))?;
    // 换值的时候把原来那行的"装饰"接过来 —— 行尾注释、缩进都挂在 Value 的 decor 上，
    // 不接的话 `kind = "full-pinyin"   # 说明` 里的注释就没了
    let mut item = toml_value(key, value);
    if let (Some(old), Some(new)) = (table.get(name), item.as_value_mut())
        && let Some(old) = old.as_value()
    {
        *new.decor_mut() = old.decor().clone();
    }
    table[name] = item;

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建不了目录 {}：{e}", dir.display()))?;
    }
    std::fs::write(path, doc.to_string()).map_err(|e| format!("写不了 {}：{e}", path.display()))?;
    Ok(())
}

/// 配置文件是不是只读的（Nix/Hjem 生成的配置是 symlink 指向只读 store，也可能直接是 444）。
/// 只读时托盘里的 `save` 写不回去，就只改内存、不落盘。
pub fn config_is_read_only(path: &Path) -> bool {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        // 文件不存在：写的时候会新建，不算只读
        Err(_) => return false,
    };
    meta.file_type().is_symlink() || meta.permissions().readonly()
}

/// 值按配置项的类型写：数字写成整数/浮点、开关写成 true/false、数组写数组，别的都是字符串
fn toml_value(key: &str, value: &str) -> toml_edit::Item {
    match key {
        "dict.max_candidates" | "dict.pool_size" | "english.limit" => match value.parse::<i64>() {
            Ok(number) => toml_edit::value(number),
            Err(_) => toml_edit::value(value),
        },
        "popup.font_size" => match value.parse::<f64>() {
            Ok(number) => toml_edit::value(number),
            Err(_) => toml_edit::value(value),
        },
        "scheme.sentence"
        | "engine.indicator"
        | "engine.chinese_punctuation"
        | "engine.predict"
        | "engine.learn"
        | "engine.bracket_pick"
        | "engine.auto_space"
        | "engine.calculator"
        | "engine.quick_symbol"
        | "engine.traditional"
        | "engine.capital_english"
        | "english.enabled"
        | "popup.show_preedit" => match parse_bool(value) {
            Some(flag) => toml_edit::value(flag),
            None => toml_edit::value(value),
        },
        "engine.toggle_keys"
        | "engine.page_keys"
        | "scheme.fuzzy"
        | "dict.packs"
        | "english.packs" => {
            let mut array = toml_edit::Array::new();
            for key in value.split(',').map(str::trim).filter(|k| !k.is_empty()) {
                array.push(key);
            }
            toml_edit::value(array)
        }
        "popup.theme" => {
            if skin::is_auto_theme(value) {
                toml_edit::value(skin::THEME_AUTO)
            } else {
                let normalized = value.trim().to_ascii_lowercase();
                if POPUP_THEMES.contains(&normalized.as_str()) {
                    toml_edit::value(normalized)
                } else {
                    toml_edit::value(value.trim())
                }
            }
        }
        "popup.layout" => match PopupLayout::parse(value) {
            Ok(layout) => toml_edit::value(layout.as_str()),
            Err(_) => toml_edit::value(value),
        },
        "popup.font" => {
            let trimmed = value.trim();
            if trimmed.eq_ignore_ascii_case("auto") {
                toml_edit::value("")
            } else {
                toml_edit::value(trimmed)
            }
        }
        "engine.left_right" => match LeftRightMode::parse(value) {
            Ok(mode) => toml_edit::value(mode.as_str()),
            Err(_) => toml_edit::value(value),
        },
        _ => toml_edit::value(value),
    }
}

/// 一份带注释的配置模板。
///
/// 就是 `crates/pliers-engine/config.example.toml` 那个文件本身 ——
/// 直接嵌进来，免得"代码里一份、仓库里一份"两边写着写着就不一样了。
/// `pliers --init-config` 会把它写到 [`config_path`]。
pub const EXAMPLE: &str = include_str!("../config.example.toml");

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn 托盘菜单样式只认分组和平铺() {
        let mut config = Config::default();
        assert_eq!(config.tray.menu, "grouped");
        config.set("tray.menu", "flat").unwrap();
        assert_eq!(config.tray.menu, "flat");
        config.set("tray.menu", "分组").unwrap();
        assert_eq!(config.tray.menu, "grouped");
        assert!(config.set("tray.menu", "fancy").is_err());
        assert_eq!(config.tray.menu, "grouped", "报错了就不该改动");

        let config = Config::parse("[tray]\nmenu = \"flat\"\n").unwrap();
        assert_eq!(config.tray.menu, "flat");
    }

    #[test]
    fn 只读或符号链接的配置被认出来() {
        let dir = std::env::temp_dir().join(format!("pliers-ro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 不存在的文件：可写（写的时候会新建）
        let missing = dir.join("missing.toml");
        assert!(!config_is_read_only(&missing));

        // 普通可写文件
        let writable = dir.join("writable.toml");
        std::fs::write(&writable, "x").unwrap();
        assert!(!config_is_read_only(&writable));

        // 只读（444）文件
        let readonly = dir.join("readonly.toml");
        std::fs::write(&readonly, "x").unwrap();
        let mut perms = std::fs::metadata(&readonly).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&readonly, perms).unwrap();
        assert!(config_is_read_only(&readonly));

        // 符号链接（Nix/Hjem 生成的配置就是指向只读 store 的 symlink）
        #[cfg(unix)]
        {
            let link = dir.join("link.toml");
            std::os::unix::fs::symlink(&writable, &link).unwrap();
            assert!(config_is_read_only(&link));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 在线改方案_换_kind_会带走键位和整句开关() {
        let mut config = Config::default();
        config.set("scheme.kind", "double-pinyin").unwrap();
        config.set("scheme.layout", "flypy").unwrap();
        config.set("scheme.sentence", "false").unwrap();
        assert!(matches!(
            &config.scheme,
            SchemeConfig::DoublePinyin { layout, sentence, .. } if layout == "flypy" && !*sentence
        ));

        // 切到全拼再切回双拼：键位和整句开关都还在，不用重设
        config.set("scheme.kind", "full-pinyin").unwrap();
        assert!(matches!(
            config.scheme,
            SchemeConfig::FullPinyin {
                sentence: false,
                ..
            }
        ));
        config.set("scheme.kind", "double-pinyin").unwrap();
        assert!(matches!(
            &config.scheme,
            SchemeConfig::DoublePinyin { layout, sentence, .. } if layout == "flypy" && !*sentence
        ));
    }

    #[test]
    fn 码表库跟拼音词库是两个文件() {
        // 默认名字跟 wubi.db / english.db 一个命名法：文件名就是种类
        assert!(
            default_dict_path().ends_with("pinyin.db"),
            "{:?}",
            default_dict_path()
        );
        assert!(default_wubi_path().ends_with("wubi.db"));
        assert_ne!(default_dict_path(), default_wubi_path());

        // 下面都用显式路径 —— 默认路径在开发机上可能真有库，测试不该去碰它
        let mut config = Config::default();
        config.set("dict.path", "/tmp/我的拼音库.db").unwrap();
        config.set("dict.wubi_path", "/tmp/我的五笔.db").unwrap();
        assert_eq!(
            config.dict_path(),
            std::path::PathBuf::from("/tmp/我的拼音库.db")
        );
        assert_eq!(
            config.wubi_path(),
            std::path::PathBuf::from("/tmp/我的五笔.db")
        );
        assert_ne!(config.dict_path(), config.wubi_path());
        assert!(config.set("dict.wubi_path", "   ").is_err(), "空的路径不认");
    }

    #[test]
    fn 换到五笔就开码表库() {
        let mut config = Config::default();
        // 显式路径：别让测试顺着默认路径去看（更别去动）开发机上那份真库
        config.set("dict.path", "/tmp/拼音.db").unwrap();
        config.set("dict.wubi_path", "/tmp/五笔.db").unwrap();
        for kind in ["full-pinyin", "double-pinyin"] {
            config.set("scheme.kind", kind).unwrap();
            assert_eq!(config.active_dict_path(), config.dict_path(), "{kind}");
        }
        config.set("scheme.kind", "wubi").unwrap();
        assert_eq!(config.active_dict_path(), config.wubi_path());
    }

    #[test]
    fn 老名字的词库会自动改名过来() {
        let dir = std::env::temp_dir().join(format!("pliers-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 老名字（dict.db）那份在、新名字（pinyin.db）那份不在：问路径时就该改名过来，
        // 连 sha256 小抄一起搬 —— 不然 pliers update 会白下 27 MB
        std::fs::write(dir.join("dict.db"), "假装是个库").unwrap();
        std::fs::write(dir.join("dict.db.asset-sha256"), "abc\n").unwrap();

        let mut config = Config::default();
        let want = dir.join("pinyin.db");
        config
            .set("dict.path", &want.display().to_string())
            .unwrap();
        assert_eq!(config.dict_path(), want);
        assert!(want.exists(), "老名字那份该被改名成新名字");
        assert!(!dir.join("dict.db").exists(), "老名字不该留着");
        assert_eq!(
            std::fs::read_to_string(dir.join("pinyin.db.asset-sha256")).unwrap(),
            "abc\n"
        );

        // 只做一次：再问还是它，也不会把别的东西搬来搬去
        assert_eq!(config.dict_path(), want);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 在线改配置_值不对就报错而且不改动() {
        let mut config = Config::default();
        assert!(
            config
                .set("scheme.layout", "flpy")
                .unwrap_err()
                .contains("flypy")
        );
        assert!(config.set("dict.max_candidates", "99").is_err());
        assert!(config.set("dict.max_candidates", "x").is_err());
        assert!(
            config.set("dict.pool_size", "3").is_err(),
            "池子比一页小，翻页就翻不动了"
        );
        assert!(config.set("engine.toggle_keys", "ctrl+alt").is_err());
        assert!(config.set("engine.indicator", "maybe").is_err());
        assert!(config.set("engine.start_mode", "火星文").is_err());
        assert!(
            config
                .set("nosuch.key", "1")
                .unwrap_err()
                .contains("不认识的配置项")
        );
        // 报错的那几项都没生效
        assert_eq!(config.dict.max_candidates, 7);
        assert_eq!(config.dict.pool_size, 90);
    }

    #[test]
    fn 在线改配置_词库和开关() {
        let mut config = Config::default();
        config.set("dict.path", "/tmp/别的库.db").unwrap();
        config.set("dict.max_candidates", "5").unwrap();
        config.set("dict.pool_size", "50").unwrap();
        config
            .set("engine.toggle_keys", "ctrl+space, shift")
            .unwrap();
        config.set("engine.indicator", "off").unwrap();
        config.set("engine.chinese_punctuation", "off").unwrap();
        config.set("engine.start_mode", "english").unwrap();
        assert_eq!(config.dict.path, "/tmp/别的库.db");
        assert_eq!(config.dict.max_candidates, 5);
        assert_eq!(config.dict.pool_size, 50);
        assert_eq!(config.engine.toggle_keys, ["ctrl+space", "shift"]);
        assert!(!config.engine.indicator);
        assert!(!config.engine.chinese_punctuation);
        assert_eq!(config.engine.start_mode, Mode::English);
    }

    #[test]
    fn 在线改配置_英文候选() {
        let mut config = Config::default();
        // 默认是开着的，一次 5 个，词表指向数据目录里那个文件
        let settings = config.settings().unwrap();
        assert!(settings.english);
        assert_eq!(settings.english_limit, 5);
        assert_eq!(
            settings.english_path.unwrap(),
            default_english_path(),
            "默认词表是独立那个文件"
        );
        assert!(settings.english_extra.is_none());

        config.set("english.enabled", "off").unwrap();
        config.set("english.limit", "3").unwrap();
        config.set("english.path", "~/words.txt").unwrap();
        config.set("english.extra", "~/my-words.txt").unwrap();
        let settings = config.settings().unwrap();
        assert!(!settings.english);
        assert_eq!(settings.english_limit, 3);
        // `~` 要展开（词表路径跟词库路径一个规矩）
        for path in [
            settings.english_path.clone().unwrap(),
            settings.english_extra.clone().unwrap(),
        ] {
            assert!(!path.to_string_lossy().starts_with('~'), "{path:?}");
        }

        // 词表路径不能空（想清掉就删文件）；自己加词那份清空 = 不加
        assert!(config.set("english.path", "").is_err());
        config.set("english.extra", "").unwrap();
        assert!(config.settings().unwrap().english_extra.is_none());

        // 个数得是 1-9
        assert!(config.set("english.limit", "0").is_err());
        assert!(config.set("english.limit", "99").is_err());
        assert_eq!(config.english.limit, 3, "报错了就不该改动");
    }

    #[test]
    fn 写回配置文件_注释和别的项都留着() {
        let path = std::env::temp_dir().join(format!(
            "pliers-config-test-{}-{:?}.toml",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(
            &path,
            "# 我手写的注释\n[scheme]\nkind = \"full-pinyin\"   # 行尾也要留着\n\n[dict]\nmax_candidates = 9\n",
        )
        .unwrap();

        write_setting(&path, "scheme.kind", "double-pinyin").unwrap();
        write_setting(&path, "scheme.layout", "flypy").unwrap();
        write_setting(&path, "dict.max_candidates", "5").unwrap();
        write_setting(&path, "engine.toggle_keys", "ctrl+space,shift").unwrap();
        // 英文候选这几项：开关要写成 true/false、个数要写成整数（写成字符串下次就读不了）
        write_setting(&path, "english.enabled", "false").unwrap();
        write_setting(&path, "english.limit", "3").unwrap();
        write_setting(&path, "english.path", "~/words.txt").unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# 我手写的注释"), "注释没了：\n{text}");
        assert!(text.contains("# 行尾也要留着"), "行尾注释没了：\n{text}");
        let config = Config::parse(&text).unwrap();
        assert!(matches!(
            &config.scheme,
            SchemeConfig::DoublePinyin { layout, .. } if layout == "flypy"
        ));
        assert_eq!(config.dict.max_candidates, 5);
        assert_eq!(config.engine.toggle_keys, ["ctrl+space", "shift"]);
        assert!(!config.english.enabled);
        assert_eq!(config.english.limit, 3);
        assert_eq!(config.english.path, "~/words.txt");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 写回配置文件_值和项都要先验过() {
        let path = std::env::temp_dir().join(format!(
            "pliers-config-test-bad-{}-{:?}.toml",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_file(&path);
        assert!(write_setting(&path, "scheme.layout", "flpy").is_err());
        assert!(write_setting(&path, "nosuch.key", "1").is_err());
        assert!(!path.exists(), "验不过就不该写文件");
    }

    #[test]
    fn 在线改配置_码表才有名字() {
        let mut config = Config::default();
        assert!(config.set("scheme.name", "wubi").is_err(), "全拼没有码表名");
        config.set("scheme.kind", "wubi").unwrap();
        assert!(matches!(&config.scheme, SchemeConfig::Wubi { name, .. } if name == "wubi"));
        config.set("scheme.name", "cangjie").unwrap();
        assert!(matches!(&config.scheme, SchemeConfig::Wubi { name, .. } if name == "cangjie"));
        assert!(
            config.set("scheme.layout", "flypy").is_err(),
            "码表没有键位"
        );
    }

    #[test]
    fn 默认就是全拼() {
        let config = Config::parse("").unwrap();
        assert!(matches!(config.scheme, SchemeConfig::FullPinyin { .. }));
        assert_eq!(config.dict.max_candidates, 7);
        assert_eq!(config.popup.theme, "auto");
    }

    #[test]
    fn 能配双拼() {
        let config = Config::parse(
            r#"
            [scheme]
            kind = "double-pinyin"
            layout = "flypy"

            [dict]
            max_candidates = 5
            path = "/tmp/x.db"
            "#,
        )
        .unwrap();
        match &config.scheme {
            SchemeConfig::DoublePinyin { layout, .. } => assert_eq!(layout, "flypy"),
            other => panic!("{other:?}"),
        }
        assert_eq!(config.dict.max_candidates, 5);
        assert_eq!(config.dict_path(), Path::new("/tmp/x.db"));
    }

    #[test]
    fn 双拼键位可以自己加() {
        let dict = crate::dict::testing::sample_dict();
        let config = Config::parse(
            r#"
            [scheme]
            kind = "double-pinyin"
            layout = "natural"

            [scheme.keys]
            ao = "c"
            "#,
        )
        .unwrap();
        match &config.scheme {
            SchemeConfig::DoublePinyin { keys, .. } => assert_eq!(keys["ao"], "c"),
            other => panic!("{other:?}"),
        }
        // 能建出来就说明键位是完整的（不完整会报错）
        assert!(config.build_scheme(&dict).is_ok());
    }

    #[test]
    fn 键位从零写也行() {
        let dict = crate::dict::testing::sample_dict();
        // 一套完整的自定义键位（这里直接抄自然码，证明"从零写"这条路是通的）
        let mut keys = String::new();
        for (finals, key) in [
            ("zh", 'v'),
            ("ch", 'i'),
            ("sh", 'u'),
            ("iang", 'd'),
            ("uang", 'd'),
            ("iong", 's'),
            ("ing", 'y'),
            ("uan", 'r'),
            ("van", 'r'),
            ("iao", 'c'),
            ("ian", 'm'),
            ("ang", 'h'),
            ("eng", 'g'),
            ("ong", 's'),
            ("uai", 'y'),
            ("iu", 'q'),
            ("ia", 'w'),
            ("ua", 'w'),
            ("ve", 't'),
            ("ue", 't'),
            ("uo", 'o'),
            ("un", 'p'),
            ("vn", 'p'),
            ("en", 'f'),
            ("an", 'j'),
            ("ao", 'k'),
            ("ai", 'l'),
            ("ei", 'z'),
            ("ie", 'x'),
            ("ui", 'v'),
            ("ou", 'b'),
            ("in", 'n'),
        ] {
            keys.push_str(&format!("{finals} = \"{key}\"\n"));
        }
        let config = Config::parse(&format!(
            "[scheme]\nkind = \"double-pinyin\"\nlayout = \"none\"\n[scheme.keys]\n{keys}"
        ))
        .unwrap();
        assert!(config.build_scheme(&dict).is_ok());
    }

    #[test]
    fn 键位漏了韵母会在启动时说不清哪里错() {
        let dict = crate::dict::testing::sample_dict();
        let config = Config::parse(
            "[scheme]\nkind = \"double-pinyin\"\nlayout = \"none\"\n[scheme.keys]\nzh = \"v\"\n",
        )
        .unwrap();
        let message = match config.build_scheme(&dict) {
            Ok(_) => panic!("键位不完整就该报错"),
            Err(e) => e.to_string(),
        };
        assert!(message.contains("缺韵母"), "{message}");
        assert!(
            message.contains("scheme.keys"),
            "错误信息要指出改哪儿：{message}"
        );
        assert!(
            message.contains("ai") || message.contains("ao"),
            "要说清缺哪个：{message}"
        );
    }

    #[test]
    fn 切换键和初始模式可以配() {
        // 默认：Ctrl+空格，中文
        let settings = Config::parse("").unwrap().settings().unwrap();
        assert!(settings.toggle_keys.ctrl_space);
        assert!(!settings.toggle_keys.shift_tap);
        assert_eq!(settings.start_mode, Mode::Chinese);
        assert!(settings.indicator);

        // 两个都要
        let config =
            Config::parse("[engine]\ntoggle_keys = [\"ctrl+space\", \"shift\"]\n").unwrap();
        let settings = config.settings().unwrap();
        assert!(settings.toggle_keys.ctrl_space && settings.toggle_keys.shift_tap);

        // 空数组 = 不要切换键
        let config = Config::parse("[engine]\ntoggle_keys = []\n").unwrap();
        assert!(!config.settings().unwrap().toggle_keys.enabled());

        // 启动就是英文 + 不要提示
        let config =
            Config::parse("[engine]\nstart_mode = \"english\"\nindicator = false\n").unwrap();
        let settings = config.settings().unwrap();
        assert_eq!(settings.start_mode, Mode::English);
        assert!(!settings.indicator);
    }

    #[test]
    fn 切换键写错了要报错() {
        let config = Config::parse("[engine]\ntoggle_keys = [\"ctrl+alt+del\"]\n").unwrap();
        let message = match config.settings() {
            Ok(_) => panic!("不认识的切换键该报错"),
            Err(e) => e.to_string(),
        };
        assert!(
            message.contains("ctrl+space"),
            "错误信息该说清能写什么：{message}"
        );

        // start_mode 只认 chinese / english
        assert!(Config::parse("[engine]\nstart_mode = \"zh\"\n").is_err());
    }

    #[test]
    fn 能配五笔码表() {
        let config = Config::parse("[scheme]\nkind = \"table\"\nname = \"wubi\"\n").unwrap();
        match &config.scheme {
            SchemeConfig::Wubi { name, .. } => assert_eq!(name, "wubi"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn 波浪号会展开() {
        // 不改进程的 HOME：cargo test 是多线程跑的，改全局环境变量会跟
        // 「在线改配置_英文候选」那种顺带算默认路径的测试打架
        let home = Path::new("/home/tester");
        assert_eq!(expand_with_home("~/a/b", home), home.join("a/b"));
        assert_eq!(expand_with_home("/abs/path", home), Path::new("/abs/path"));
    }

    #[test]
    fn 配置写错了要报错而不是默默用默认值() {
        // kind 拼错
        assert!(Config::parse("[scheme]\nkind = \"quanpin\"\n").is_err());
        // 双拼键位名字不认识（build_scheme 里会报错，这里先验预设表）
        let config =
            Config::parse("[scheme]\nkind = \"double-pinyin\"\nlayout = \"zi Ran Ma\"\n").unwrap();
        match &config.scheme {
            SchemeConfig::DoublePinyin { layout, .. } => assert!(Layout::preset(layout).is_none()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn 模板本身必须是合法配置() {
        let config = Config::parse(EXAMPLE).expect("仓库里那份示例配置要能解析");
        assert!(matches!(config.scheme, SchemeConfig::FullPinyin { .. }));
    }

    #[test]
    fn 联想开关默认关且可配可写() {
        let mut config = Config::default();
        assert!(!config.engine.predict);
        assert!(!config.settings().unwrap().predict);

        let parsed = Config::parse("[engine]\npredict = true\n").unwrap();
        assert!(parsed.engine.predict);
        assert!(parsed.settings().unwrap().predict);

        config.set("engine.predict", "on").unwrap();
        assert!(config.engine.predict);

        let dir = std::env::temp_dir().join(format!("pliers-cfg-predict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        write_setting(&path, "engine.predict", "true").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("predict = true"), "{text}");
        assert!(Config::parse(&text).unwrap().engine.predict);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 候选框主题默认跟随系统浅色且支持切换和写回() {
        let mut config = Config::default();
        assert_eq!(config.popup.theme, "auto");
        assert_eq!(config.resolve_skin().unwrap().name, "light");
        assert_eq!(
            config.resolve_skin_for(SystemColorScheme::Light).unwrap().name,
            "light"
        );
        assert_eq!(
            config.resolve_skin_for(SystemColorScheme::Dark).unwrap().name,
            "dark"
        );

        config.set("popup.theme", "nord").unwrap();
        assert_eq!(config.popup.theme, "nord");

        config.set("popup.theme", "Tokyo-Night").unwrap();
        assert_eq!(config.popup.theme, "tokyo-night");

        config.set("popup.theme", "system").unwrap();
        assert_eq!(config.popup.theme, "auto");

        assert!(config.set("popup.theme", "unknown-theme").is_err());
        assert_eq!(config.popup.theme, "auto", "报错了就不该改动");

        let parsed = Config::parse("[popup]\ntheme = \"catppuccin-mocha\"\n").unwrap();
        assert_eq!(parsed.popup.theme, "catppuccin-mocha");

        let dir = std::env::temp_dir().join(format!("pliers-theme-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("config.toml");
        write_setting(&path, "popup.theme", "gruvbox-dark").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(Config::parse(&text).unwrap().popup.theme, "gruvbox-dark");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 自定义内联方案免词库运行且支持满码自动上屏() {
        let dir = std::env::temp_dir().join(format!("pliers-custom-ime-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let scheme_file = dir.join("sym.toml");
        std::fs::write(
            &scheme_file,
            r#"
name = "sym"
label = "快捷符号"
kind = "table"
max_code_len = 2
auto_commit = true

[entries]
ok = ["✓"]
no = ["✗"]
"#,
        )
        .unwrap();

        let mut config = Config::default();
        config.dict.user_path = dir.join("user.db").display().to_string();
        config.scheme = SchemeConfig::Custom {
            name: scheme_file.display().to_string(),
        };
        let mut engine = crate::Engine::from_config(&config).unwrap();
        assert_eq!(engine.scheme_label(), "快捷符号");

        let press = |ch: char| crate::KeyInput {
            keycode: ch as u32,
            ..crate::KeyInput::press(crate::Key::Char(ch))
        };
        let first = engine.on_key(press('o'));
        assert!(matches!(first, crate::Action::UpdatePreedit(ref p) if p.candidates == ["✓"]));
        // 第 2 码达到 max_code_len 且候选唯一，应自动上屏「✓」
        let second = engine.on_key(press('k'));
        assert_eq!(second, crate::Action::Commit("✓".to_string()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 候选框字体支持切换与_auto_恢复默认() {
        let mut config = Config::default();
        assert_eq!(config.popup.font, None);

        config.set("popup.font", "Noto Serif CJK SC").unwrap();
        assert_eq!(config.popup.font.as_deref(), Some("Noto Serif CJK SC"));

        // `auto` 或空串均可恢复自动字体选择
        config.set("popup.font", "auto").unwrap();
        assert_eq!(config.popup.font, None);

        config.set("popup.font", "LXGW WenKai").unwrap();
        config.set("popup.font", "").unwrap();
        assert_eq!(config.popup.font, None);

        let dir = std::env::temp_dir().join(format!("pliers-font-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        write_setting(&path, "popup.font", "Noto Serif CJK SC").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            Config::parse(&text).unwrap().popup.font.as_deref(),
            Some("Noto Serif CJK SC")
        );
        write_setting(&path, "popup.font", "auto").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            Config::parse(&text).unwrap().resolve_skin().unwrap().font,
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
