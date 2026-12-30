//! 基于 `ratatui` + `crossterm` 的统一全屏双缓冲 TUI 组件库。
//!
//! 所有交互管理页（`dict` / `config` / `scheme` / `skin` / `user` / `init`）共用同一套布局、
//! 配色、快捷键与弹窗组件：
//! * 使用 AlternateScreen + 双缓冲 diff 渲染，彻底消除闪烁与滚动污染；
//! * 宽屏自动采用「左侧列表 + 右侧当前项详细作用说明」分栏，窄屏自动切为上下分栏；
//! * 支持 `/` 实时过滤、快捷键（小写单选 / 大写全部）、子页面选择弹窗、文本编辑与二次确认弹窗。

use std::io;

use ratatui::style::Color;

mod dialogs;
mod render;
mod session;

#[cfg(test)]
mod tests;

pub(crate) use render::render_list_page_buffer;
pub use session::{ListNav, Session};

/// 颜色语义级别
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Normal,
    Accent,
    Good,
    Warn,
    Bad,
    Muted,
}

impl Tone {
    fn color(self) -> Color {
        match self {
            Self::Normal => Color::Reset,
            Self::Accent => Color::Cyan,
            Self::Good => Color::Green,
            Self::Warn => Color::Yellow,
            Self::Bad => Color::Red,
            Self::Muted => Color::DarkGray,
        }
    }
}

/// 顶部操作反馈提示
#[derive(Debug, Clone)]
pub struct Feedback {
    pub tone: Tone,
    pub message: String,
}

impl Feedback {
    pub fn ok(msg: impl Into<String>) -> Self {
        Self {
            tone: Tone::Good,
            message: format!("✓ {}", msg.into()),
        }
    }

    pub fn warn(msg: impl Into<String>) -> Self {
        Self {
            tone: Tone::Warn,
            message: format!("! {}", msg.into()),
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            tone: Tone::Bad,
            message: format!("✗ {}", msg.into()),
        }
    }

    pub fn info(msg: impl Into<String>) -> Self {
        Self {
            tone: Tone::Accent,
            message: format!("· {}", msg.into()),
        }
    }
}

/// 右侧详情卡片中的单行内容
#[derive(Debug, Clone)]
pub enum DetailLine {
    /// 键值行：`标签：内容`
    Kv {
        label: String,
        value: String,
        tone: Tone,
    },
    /// 普通说明段落
    Text(String),
    /// 小节标题
    Section(String),
    /// 枚举选项预览行（在详情面板里直接列出该项的所有可选值及作用）
    OptionItem {
        name: String,
        desc: String,
        active: bool,
    },
    /// 空行分隔
    Blank,
}

impl DetailLine {
    pub fn kv(label: impl Into<String>, value: impl Into<String>, tone: Tone) -> Self {
        Self::Kv {
            label: label.into(),
            value: value.into(),
            tone,
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    pub fn section(title: impl Into<String>) -> Self {
        Self::Section(title.into())
    }

    pub fn option(name: impl Into<String>, desc: impl Into<String>, active: bool) -> Self {
        Self::OptionItem {
            name: name.into(),
            desc: desc.into(),
            active,
        }
    }
}

/// 统一列表页中的一项
#[derive(Debug, Clone)]
pub struct ListEntry {
    /// 左列主名称
    pub label: String,
    /// 状态 / 当前值短标签（如 `已启用`、`开`、`内置`）
    pub badge: String,
    /// `badge` 的颜色语义
    pub badge_tone: Tone,
    /// 列表行右侧简短摘要
    pub summary: String,
    /// 参与 `/` 实时搜索的隐藏/完整关键字
    pub search_text: String,
    /// 是否处于当前生效/已勾选状态
    pub active: bool,
    /// 右侧详情面板标题
    pub detail_title: String,
    /// 右侧详情面板内容
    pub detail_lines: Vec<DetailLine>,
}

/// 页面快捷键定义
#[derive(Debug, Clone, Copy)]
pub struct Hotkey {
    /// 触发按键（小写字母或 `' '`）
    pub key: char,
    /// 底部提示栏文案
    pub label: &'static str,
    /// 若为 true，则对应大写字母表示「作用于全部」
    pub allow_all: bool,
}

/// 列表页配置
pub struct ListPageSpec<'a> {
    pub title: &'a str,
    pub subtitle: &'a str,
    pub status_line: &'a str,
    pub list_title: &'a str,
    pub detail_panel_title: &'a str,
    pub feedback: Option<&'a Feedback>,
    pub entries: &'a [ListEntry],
    pub hotkeys: &'a [Hotkey],
    pub searchable: bool,
    /// true = 左侧显示 `[x]/[ ]` 复选框；false = 激活项显示 `●` 绿点
    pub checkbox_style: bool,
    /// Enter 键在底部提示栏的说明（None 则不显示 Enter 提示）
    pub enter_label: Option<&'a str>,
    /// 可选顶栏多标签页：`(所有标签名, 当前激活下标)`，支持 `Tab` / `Shift+Tab` / `1-9` 切页
    pub tabs: Option<(&'a [&'a str], usize)>,
}

/// 列表页交互事件
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEvent {
    /// 按 Enter 选中原列表第 `usize` 项
    Select(usize),
    /// 按下已注册的快捷键
    Hotkey { key: char, all: bool, index: usize },
    /// 切换到顶栏指定下标的标签页
    SwitchTab(usize),
    /// 按 Esc / q / Ctrl+C 退出页面
    Quit,
}

/// 子页面（模态选择框）中的单个选项
#[derive(Debug, Clone)]
pub struct ChoiceItem {
    /// 左侧选项名
    pub label: String,
    /// 右侧作用说明
    pub desc: String,
    /// 是否当前生效值
    pub active: bool,
}

// ---- 独立快捷入口（单次交互后即退出）-----------------------------------------

pub fn choose_once(
    title: &str,
    subtitle: &str,
    desc: &str,
    choices: &[ChoiceItem],
    initial: usize,
) -> io::Result<Option<usize>> {
    let mut session = Session::enter()?;
    session.select_page(title, subtitle, title, desc, choices, initial)
}

pub fn input_once(
    title: &str,
    subtitle: &str,
    desc: &str,
    initial: &str,
) -> io::Result<Option<String>> {
    let mut session = Session::enter()?;
    session.input_page(title, subtitle, title, desc, initial)
}

pub fn confirm_once(
    title: &str,
    message: &str,
    danger: bool,
    default_yes: bool,
) -> io::Result<bool> {
    let mut session = Session::enter()?;
    session.confirm_modal(title, message, danger, default_yes)
}

pub fn multi_select_once(
    title: &str,
    subtitle: &str,
    entries: &[ListEntry],
    initial_checked: &[bool],
) -> io::Result<Option<Vec<usize>>> {
    let mut session = Session::enter()?;
    session.multi_select_page(title, subtitle, entries, initial_checked)
}
