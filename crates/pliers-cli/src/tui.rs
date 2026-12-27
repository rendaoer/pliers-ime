//! 基于 `ratatui` + `crossterm` 的统一全屏双缓冲 TUI 组件库。
//!
//! 所有交互管理页（`dict` / `config` / `scheme` / `skin` / `user` / `init`）共用同一套布局、
//! 配色、快捷键与弹窗组件：
//! * 使用 AlternateScreen + 双缓冲 diff 渲染，彻底消除闪烁与滚动污染；
//! * 宽屏自动采用「左侧列表 + 右侧当前项详细作用说明」分栏，窄屏自动切为上下分栏；
//! * 支持 `/` 实时过滤、快捷键（小写单选 / 大写全部）、子页面选择弹窗、文本编辑与二次确认弹窗。

use std::io::{self, Stdout};
use std::sync::Once;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap,
};
use ratatui::{Frame, Terminal};

use crate::ui;

static PANIC_HOOK_ONCE: Once = Once::new();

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
}

/// 列表页交互事件
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEvent {
    /// 按 Enter 选中原列表第 `usize` 项
    Select(usize),
    /// 按下已注册的快捷键
    Hotkey {
        key: char,
        all: bool,
        index: usize,
    },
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

/// 全屏 TUI 终端会话守卫：Drop 时自动还原原始模式与主屏幕
pub struct Session {
    terminal: Terminal<CrosstermBackend<Stdout>>,
    active: bool,
}

impl Session {
    pub fn enter() -> io::Result<Self> {
        PANIC_HOOK_ONCE.call_once(|| {
            let prev = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                let _ = disable_raw_mode();
                let _ = execute!(io::stdout(), LeaveAlternateScreen);
                prev(info);
            }));
        });

        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(err) = execute!(stdout, EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(err);
        }
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = match Terminal::new(backend) {
            Ok(t) => t,
            Err(err) => {
                let _ = disable_raw_mode();
                let _ = execute!(io::stdout(), LeaveAlternateScreen);
                return Err(err);
            }
        };
        terminal.clear()?;
        Ok(Self {
            terminal,
            active: true,
        })
    }

    /// 临时挂起全屏 TUI 以在普通终端打印长耗时输出（如下载词包进度、启动编辑器），结束后自动恢复
    pub fn suspend<T, F: FnOnce() -> T>(&mut self, pause_before_resume: bool, f: F) -> io::Result<T> {
        if self.active {
            disable_raw_mode()?;
            execute!(self.terminal.backend_mut(), LeaveAlternateScreen)?;
            self.terminal.show_cursor()?;
            self.active = false;
        }
        let result = f();
        if pause_before_resume {
            use std::io::Write;
            print!("\n{}", ui::dim("按任意键返回…"));
            let _ = io::stdout().flush();
            let _ = enable_raw_mode();
            let _ = wait_key();
            let _ = disable_raw_mode();
        }
        enable_raw_mode()?;
        execute!(self.terminal.backend_mut(), EnterAlternateScreen)?;
        self.terminal.hide_cursor()?;
        self.terminal.clear()?;
        self.active = true;
        Ok(result)
    }

    /// 运行统一的全屏列表+详情管理页
    pub fn run_list_page(
        &mut self,
        spec: &ListPageSpec<'_>,
        cursor: &mut usize,
    ) -> io::Result<PageEvent> {
        let mut query = String::new();
        let mut searching = false;
        let mut state = ListState::default();

        if !spec.entries.is_empty() {
            *cursor = (*cursor).min(spec.entries.len() - 1);
        } else {
            *cursor = 0;
        }

        loop {
            let visible = filter_indices(spec.entries, &query);
            let selected_pos = if visible.is_empty() {
                None
            } else {
                let pos = visible.iter().position(|&i| i == *cursor).unwrap_or(0);
                *cursor = visible[pos];
                Some(pos)
            };
            state.select(selected_pos);

            self.terminal.draw(|frame| {
                render_list_page(frame, spec, &visible, &mut state, &query, searching);
            })?;

            let key = wait_key()?;
            if is_ctrl_c(key) {
                return Ok(PageEvent::Quit);
            }

            if searching {
                match key.code {
                    KeyCode::Esc => {
                        searching = false;
                        query.clear();
                    }
                    KeyCode::Enter => {
                        searching = false;
                    }
                    KeyCode::Backspace => {
                        query.pop();
                    }
                    KeyCode::Up => move_cursor(&visible, cursor, -1),
                    KeyCode::Down => move_cursor(&visible, cursor, 1),
                    KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                        query.push(c);
                    }
                    _ => {}
                }
                continue;
            }

            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {
                    if !query.is_empty() {
                        query.clear();
                    } else {
                        return Ok(PageEvent::Quit);
                    }
                }
                KeyCode::Up | KeyCode::Char('k') => move_cursor(&visible, cursor, -1),
                KeyCode::Down | KeyCode::Char('j') => move_cursor(&visible, cursor, 1),
                KeyCode::PageUp => move_cursor(&visible, cursor, -8),
                KeyCode::PageDown => move_cursor(&visible, cursor, 8),
                KeyCode::Home => {
                    if let Some(&first) = visible.first() {
                        *cursor = first;
                    }
                }
                KeyCode::End => {
                    if let Some(&last) = visible.last() {
                        *cursor = last;
                    }
                }
                KeyCode::Char('/') if spec.searchable => {
                    searching = true;
                }
                KeyCode::Enter => {
                    if !visible.is_empty() {
                        return Ok(PageEvent::Select(*cursor));
                    }
                }
                KeyCode::Char(c) => {
                    let lower = c.to_ascii_lowercase();
                    if let Some(hk) = spec.hotkeys.iter().find(|h| h.key == lower) {
                        let is_upper = c.is_ascii_uppercase();
                        if (!is_upper || hk.allow_all) && (!visible.is_empty() || is_upper) {
                            return Ok(PageEvent::Hotkey {
                                key: lower,
                                all: is_upper,
                                index: *cursor,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// 全屏子页面选择框（用于 `config` 子页面、向导单选等）：清晰展示标题、作用说明及每个选项的作用
    pub fn select_page(
        &mut self,
        page_title: &str,
        page_subtitle: &str,
        item_title: &str,
        item_desc: &str,
        choices: &[ChoiceItem],
        initial: usize,
    ) -> io::Result<Option<usize>> {
        if choices.is_empty() {
            return Ok(None);
        }
        let mut idx = initial.min(choices.len() - 1);
        let mut state = ListState::default();

        loop {
            state.select(Some(idx));
            self.terminal.draw(|frame| {
                let area = frame.area();
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(3),
                        Constraint::Length(5),
                        Constraint::Min(5),
                        Constraint::Length(1),
                    ])
                    .split(area);

                render_simple_header(frame, chunks[0], page_title, page_subtitle);

                let desc_block = Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(Color::Cyan))
                    .title(Span::styled(
                        format!(" {item_title} "),
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    ));
                let desc_para = Paragraph::new(vec![Line::from(vec![
                    Span::styled("作用：", Style::default().fg(Color::DarkGray)),
                    Span::raw(item_desc),
                ])])
                .block(desc_block)
                .wrap(Wrap { trim: false });
                frame.render_widget(desc_para, chunks[1]);

                let label_w = choices
                    .iter()
                    .map(|c| ui::width(&c.label))
                    .max()
                    .unwrap_or(8)
                    .clamp(8, 26);

                let items: Vec<ListItem> = choices
                    .iter()
                    .map(|c| {
                        let dot = if c.active {
                            Span::styled("● ", Style::default().fg(Color::Green))
                        } else {
                            Span::raw("  ")
                        };
                        let name = Span::styled(
                            ui::pad(&c.label, label_w),
                            Style::default().add_modifier(Modifier::BOLD),
                        );
                        let desc = Span::styled(
                            format!("  {}", c.desc),
                            Style::default().fg(Color::Gray),
                        );
                        ListItem::new(Line::from(vec![dot, name, desc]))
                    })
                    .collect();

                let list_block = Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .title(" 可选值（● 当前生效） ");

                let list = List::new(items)
                    .block(list_block)
                    .highlight_symbol("❯ ")
                    .highlight_style(
                        Style::default()
                            .bg(Color::DarkGray)
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    );
                frame.render_stateful_widget(list, chunks[2], &mut state);

                render_footer(
                    frame,
                    chunks[3],
                    "↑↓/jk 移动  ·  Enter 确认修改  ·  Esc/q 返回上一级",
                );
            })?;

            let key = wait_key()?;
            if is_ctrl_c(key) {
                return Ok(None);
            }
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => return Ok(None),
                KeyCode::Enter => return Ok(Some(idx)),
                KeyCode::Up | KeyCode::Char('k') => {
                    idx = idx.checked_sub(1).unwrap_or(choices.len() - 1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    idx = (idx + 1) % choices.len();
                }
                KeyCode::Home => idx = 0,
                KeyCode::End => idx = choices.len() - 1,
                _ => {}
            }
        }
    }

    /// 全屏文本输入子页面（带完整配置项作用说明、光标移动与编辑）
    pub fn input_page(
        &mut self,
        page_title: &str,
        page_subtitle: &str,
        item_title: &str,
        item_desc: &str,
        initial: &str,
    ) -> io::Result<Option<String>> {
        let mut chars: Vec<char> = initial.chars().collect();
        let mut pos = chars.len();

        loop {
            self.terminal.draw(|frame| {
                let area = frame.area();
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(3),
                        Constraint::Length(5),
                        Constraint::Length(5),
                        Constraint::Min(1),
                        Constraint::Length(1),
                    ])
                    .split(area);

                render_simple_header(frame, chunks[0], page_title, page_subtitle);

                let desc_block = Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(Color::Cyan))
                    .title(Span::styled(
                        format!(" {item_title} "),
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    ));
                let desc_para = Paragraph::new(vec![Line::from(vec![
                    Span::styled("作用：", Style::default().fg(Color::DarkGray)),
                    Span::raw(item_desc),
                ])])
                .block(desc_block)
                .wrap(Wrap { trim: false });
                frame.render_widget(desc_para, chunks[1]);

                let value: String = chars.iter().collect();
                let input_block = Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(Color::Yellow))
                    .title(" 新值 ");
                let input_para = Paragraph::new(value).block(input_block);
                frame.render_widget(input_para, chunks[2]);

                let prefix: String = chars[..pos].iter().collect();
                let cursor_x = chunks[2].x + 1 + ui::width(&prefix) as u16;
                let cursor_y = chunks[2].y + 1;
                if cursor_x < chunks[2].x + chunks[2].width.saturating_sub(1) {
                    frame.set_cursor_position((cursor_x, cursor_y));
                }

                render_footer(
                    frame,
                    chunks[4],
                    "←→/Home/End 移光标  ·  Ctrl+U 清空  ·  Enter 确认  ·  Esc 返回",
                );
            })?;

            let key = wait_key()?;
            if is_ctrl_c(key) {
                return Ok(None);
            }
            match key.code {
                KeyCode::Esc => return Ok(None),
                KeyCode::Enter => return Ok(Some(chars.into_iter().collect())),
                KeyCode::Left => pos = pos.saturating_sub(1),
                KeyCode::Right => pos = (pos + 1).min(chars.len()),
                KeyCode::Home => pos = 0,
                KeyCode::End => pos = chars.len(),
                KeyCode::Backspace => {
                    if pos > 0 {
                        pos -= 1;
                        chars.remove(pos);
                    }
                }
                KeyCode::Delete => {
                    if pos < chars.len() {
                        chars.remove(pos);
                    }
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    chars.clear();
                    pos = 0;
                }
                KeyCode::Char('w') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    while pos > 0 && chars[pos - 1].is_whitespace() {
                        pos -= 1;
                        chars.remove(pos);
                    }
                    while pos > 0 && !chars[pos - 1].is_whitespace() {
                        pos -= 1;
                        chars.remove(pos);
                    }
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    chars.insert(pos, c);
                    pos += 1;
                }
                _ => {}
            }
        }
    }

    /// 居中确认弹窗（用于高风险清理/删除操作）
    pub fn confirm_modal(
        &mut self,
        title: &str,
        message: &str,
        danger: bool,
        default_yes: bool,
    ) -> io::Result<bool> {
        let mut yes = default_yes;
        loop {
            self.terminal.draw(|frame| {
                let area = centered_rect(64, 11, frame.area());
                frame.render_widget(Clear, area);

                let border_color = if danger { Color::Red } else { Color::Cyan };
                let block = Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(border_color))
                    .title(Span::styled(
                        format!(" {title} "),
                        Style::default()
                            .fg(border_color)
                            .add_modifier(Modifier::BOLD),
                    ));
                let inner = block.inner(area);
                frame.render_widget(block, area);

                let rows = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Min(3),
                        Constraint::Length(1),
                        Constraint::Length(2),
                    ])
                    .split(inner);

                let body = Paragraph::new(message).wrap(Wrap { trim: false });
                frame.render_widget(body, rows[0]);

                let yes_style = if yes {
                    Style::default()
                        .bg(if danger { Color::Red } else { Color::Green })
                        .fg(Color::Black)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Gray)
                };
                let no_style = if !yes {
                    Style::default()
                        .bg(Color::DarkGray)
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Gray)
                };

                let buttons = Paragraph::new(Line::from(vec![
                    Span::raw("  "),
                    Span::styled("  确认 (y)  ", yes_style),
                    Span::raw("    "),
                    Span::styled("  取消 (n / Esc)  ", no_style),
                ]));
                frame.render_widget(buttons, rows[2]);
            })?;

            let key = wait_key()?;
            if is_ctrl_c(key) {
                return Ok(false);
            }
            match key.code {
                KeyCode::Esc | KeyCode::Char('n' | 'N' | 'q') => return Ok(false),
                KeyCode::Char('y' | 'Y') => return Ok(true),
                KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::Char('h' | 'l') => {
                    yes = !yes;
                }
                KeyCode::Enter => return Ok(yes),
                _ => {}
            }
        }
    }

    /// 全屏多选勾选页（用于 `init` 向导及 `dict install/enable/disable/remove` 无参交互）
    pub fn multi_select_page(
        &mut self,
        title: &str,
        subtitle: &str,
        entries: &[ListEntry],
        initial_checked: &[bool],
    ) -> io::Result<Option<Vec<usize>>> {
        if entries.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let mut checked: Vec<bool> = (0..entries.len())
            .map(|i| initial_checked.get(i).copied().unwrap_or(false))
            .collect();
        let mut cursor = 0usize;

        loop {
            let mut view_entries: Vec<ListEntry> = entries.to_vec();
            for (i, entry) in view_entries.iter_mut().enumerate() {
                entry.active = checked[i];
            }
            let selected_count = checked.iter().filter(|&&c| c).count();
            let status = format!("已勾选 {selected_count} / {} 项", entries.len());
            let hotkeys = [
                Hotkey {
                    key: ' ',
                    label: "勾选/取消",
                    allow_all: false,
                },
                Hotkey {
                    key: 'a',
                    label: "全选/全不选",
                    allow_all: false,
                },
            ];
            let spec = ListPageSpec {
                title,
                subtitle,
                status_line: &status,
                list_title: "可选项（空格勾选，Enter 确认）",
                detail_panel_title: "当前项说明",
                feedback: None,
                entries: &view_entries,
                hotkeys: &hotkeys,
                searchable: true,
                checkbox_style: true,
                enter_label: Some("确认"),
            };

            match self.run_list_page(&spec, &mut cursor)? {
                PageEvent::Select(_) => {
                    let picked: Vec<usize> = checked
                        .iter()
                        .enumerate()
                        .filter_map(|(i, &on)| on.then_some(i))
                        .collect();
                    return Ok(Some(picked));
                }
                PageEvent::Hotkey { key: ' ', index, .. } => {
                    if let Some(slot) = checked.get_mut(index) {
                        *slot = !*slot;
                    }
                }
                PageEvent::Hotkey { key: 'a', .. } => {
                    let all_on = checked.iter().all(|&on| on);
                    checked.fill(!all_on);
                }
                PageEvent::Hotkey { .. } => {}
                PageEvent::Quit => return Ok(None),
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.active {
            let _ = disable_raw_mode();
            let _ = execute!(self.terminal.backend_mut(), LeaveAlternateScreen);
            let _ = self.terminal.show_cursor();
            self.active = false;
        }
    }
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

// ---- 内部渲染与事件辅助 ------------------------------------------------------

fn render_simple_header(frame: &mut Frame, area: Rect, title: &str, subtitle: &str) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::DarkGray));
    let line = Line::from(vec![
        Span::styled(
            format!(" {title}"),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("  {subtitle}"), Style::default().fg(Color::DarkGray)),
    ]);
    frame.render_widget(Paragraph::new(line).block(block), area);
}

fn render_footer(frame: &mut Frame, area: Rect, text: &str) {
    let para = Paragraph::new(Line::from(Span::styled(
        format!(" {text}"),
        Style::default().fg(Color::DarkGray),
    )));
    frame.render_widget(para, area);
}

/// 供离线预览截图（`examples/dump_tui`）使用：将列表页渲染到内存 `ratatui::buffer::Buffer`
pub(crate) fn render_list_page_buffer(
    spec: &ListPageSpec<'_>,
    selected: usize,
    width: u16,
    height: u16,
) -> ratatui::buffer::Buffer {
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("TestBackend init");
    let visible: Vec<usize> = (0..spec.entries.len()).collect();
    let mut state = ListState::default();
    if !visible.is_empty() {
        state.select(Some(selected.min(visible.len() - 1)));
    }
    terminal
        .draw(|frame| render_list_page(frame, spec, &visible, &mut state, "", false))
        .expect("TestBackend draw");
    terminal.backend().buffer().clone()
}

fn render_list_page(
    frame: &mut Frame,
    spec: &ListPageSpec<'_>,
    visible: &[usize],
    state: &mut ListState,
    query: &str,
    searching: bool,
) {
    let area = frame.area();
    let header_height = if spec.feedback.is_some() { 5 } else { 4 };
    let search_height = if searching || !query.is_empty() { 3 } else { 0 };

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(header_height),
            Constraint::Length(search_height),
            Constraint::Min(6),
            Constraint::Length(1),
        ])
        .split(area);

    let mut header_lines = vec![
        Line::from(vec![
            Span::styled(
                format!(" {}", spec.title),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {}", spec.subtitle),
                Style::default().fg(Color::DarkGray),
            ),
        ]),
        Line::from(Span::styled(
            format!(" {}", spec.status_line),
            Style::default().fg(Color::Gray),
        )),
    ];
    if let Some(fb) = spec.feedback {
        header_lines.push(Line::from(Span::styled(
            format!(" {}", fb.message),
            Style::default()
                .fg(fb.tone.color())
                .add_modifier(Modifier::BOLD),
        )));
    }
    let header_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::DarkGray));
    frame.render_widget(Paragraph::new(header_lines).block(header_block), outer[0]);

    if search_height > 0 {
        let search_border = if searching { Color::Yellow } else { Color::DarkGray };
        let search_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(search_border))
            .title(format!(" 搜索（匹配 {}/{}） ", visible.len(), spec.entries.len()));
        let text = if searching {
            format!(" /{query}▏")
        } else {
            format!(" /{query}（按 Esc 清空）")
        };
        frame.render_widget(Paragraph::new(text).block(search_block), outer[1]);
    }

    let wide = outer[2].width >= 92;
    let body = if wide {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(56), Constraint::Percentage(44)])
            .split(outer[2])
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(62), Constraint::Percentage(38)])
            .split(outer[2])
    };

    let label_w = spec
        .entries
        .iter()
        .map(|e| ui::width(&e.label))
        .max()
        .unwrap_or(10)
        .clamp(10, 22);
    let badge_w = spec
        .entries
        .iter()
        .map(|e| ui::width(&e.badge))
        .max()
        .unwrap_or(0)
        .min(18);

    let list_items: Vec<ListItem> = visible
        .iter()
        .map(|&idx| {
            let e = &spec.entries[idx];
            let mut spans = Vec::new();
            if spec.checkbox_style {
                if e.active {
                    spans.push(Span::styled("[x] ", Style::default().fg(Color::Green)));
                } else {
                    spans.push(Span::styled("[ ] ", Style::default().fg(Color::DarkGray)));
                }
            } else if e.active {
                spans.push(Span::styled("● ", Style::default().fg(Color::Green)));
            } else {
                spans.push(Span::raw("  "));
            }

            spans.push(Span::styled(
                ui::pad(&e.label, label_w),
                Style::default().add_modifier(Modifier::BOLD),
            ));
            if badge_w > 0 {
                spans.push(Span::raw("  "));
                spans.push(Span::styled(
                    ui::pad(&e.badge, badge_w),
                    Style::default().fg(e.badge_tone.color()),
                ));
            }
            if !e.summary.is_empty() {
                spans.push(Span::raw("  "));
                spans.push(Span::styled(&e.summary, Style::default().fg(Color::DarkGray)));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();

    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Cyan))
        .title(Span::styled(
            format!(" {} ", spec.list_title),
            Style::default().fg(Color::Cyan),
        ));

    if list_items.is_empty() {
        let empty = Paragraph::new("  没有匹配项（按 Esc 清空搜索）")
            .style(Style::default().fg(Color::DarkGray))
            .block(list_block);
        frame.render_widget(empty, body[0]);
    } else {
        let list = List::new(list_items)
            .block(list_block)
            .highlight_symbol("❯ ")
            .highlight_style(
                Style::default()
                    .bg(Color::DarkGray)
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            );
        frame.render_stateful_widget(list, body[0], state);
    }

    let current_entry = state
        .selected()
        .and_then(|pos| visible.get(pos))
        .and_then(|&idx| spec.entries.get(idx));

    let detail_title = current_entry
        .map(|e| {
            if e.detail_title.is_empty() {
                spec.detail_panel_title.to_string()
            } else {
                e.detail_title.clone()
            }
        })
        .unwrap_or_else(|| spec.detail_panel_title.to_string());

    let detail_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(Span::styled(
            format!(" {detail_title} "),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));

    let mut detail_lines: Vec<Line> = Vec::new();
    if let Some(entry) = current_entry {
        for line in &entry.detail_lines {
            match line {
                DetailLine::Kv { label, value, tone } => {
                    detail_lines.push(Line::from(vec![
                        Span::styled(format!("{label}："), Style::default().fg(Color::DarkGray)),
                        Span::styled(value, Style::default().fg(tone.color())),
                    ]));
                }
                DetailLine::Text(text) => {
                    detail_lines.push(Line::from(Span::raw(text)));
                }
                DetailLine::Section(title) => {
                    detail_lines.push(Line::from(Span::styled(
                        title,
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    )));
                }
                DetailLine::OptionItem { name, desc, active } => {
                    let mark = if *active {
                        Span::styled("● ", Style::default().fg(Color::Green))
                    } else {
                        Span::styled("· ", Style::default().fg(Color::DarkGray))
                    };
                    detail_lines.push(Line::from(vec![
                        mark,
                        Span::styled(
                            name,
                            if *active {
                                Style::default()
                                    .fg(Color::Green)
                                    .add_modifier(Modifier::BOLD)
                            } else {
                                Style::default().add_modifier(Modifier::BOLD)
                            },
                        ),
                        Span::styled(format!(" — {desc}"), Style::default().fg(Color::Gray)),
                    ]));
                }
                DetailLine::Blank => detail_lines.push(Line::from("")),
            }
        }
    }
    let detail_para = Paragraph::new(detail_lines)
        .block(detail_block)
        .wrap(Wrap { trim: false });
    frame.render_widget(detail_para, body[1]);

    let mut hints = vec!["↑↓/jk 移动".to_string()];
    if spec.searchable {
        hints.push("/ 搜索".to_string());
    }
    if let Some(enter_lbl) = spec.enter_label {
        hints.push(format!("Enter {enter_lbl}"));
    }
    let mut has_upper = false;
    for hk in spec.hotkeys {
        let key_name = if hk.key == ' ' {
            "Space".to_string()
        } else {
            hk.key.to_string()
        };
        if hk.allow_all {
            has_upper = true;
        }
        hints.push(format!("{key_name} {}", hk.label));
    }
    if has_upper {
        hints.push("大写=全部".to_string());
    }
    hints.push("Esc/q 退出".to_string());

    render_footer(frame, outer[3], &hints.join("  ·  "));
}

fn filter_indices(entries: &[ListEntry], query: &str) -> Vec<usize> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return (0..entries.len()).collect();
    }
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            e.label.to_ascii_lowercase().contains(&q)
                || e.summary.to_ascii_lowercase().contains(&q)
                || e.search_text.to_ascii_lowercase().contains(&q)
        })
        .map(|(i, _)| i)
        .collect()
}

fn move_cursor(visible: &[usize], cursor: &mut usize, delta: isize) {
    if visible.is_empty() {
        return;
    }
    let pos = visible.iter().position(|&i| i == *cursor).unwrap_or(0) as isize;
    let len = visible.len() as isize;
    let next = (pos + delta).rem_euclid(len) as usize;
    *cursor = visible[next];
}

fn wait_key() -> io::Result<KeyEvent> {
    loop {
        if event::poll(Duration::from_millis(200))?
            && let Event::Key(key) = event::read()?
            && matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
        {
            return Ok(key);
        }
    }
}

fn is_ctrl_c(key: KeyEvent) -> bool {
    key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)
}

fn centered_rect(percent_x: u16, height: u16, area: Rect) -> Rect {
    let popup_w = (area.width.saturating_mul(percent_x) / 100)
        .max(44)
        .min(area.width);
    let popup_h = height.min(area.height);
    let x = area.x + area.width.saturating_sub(popup_w) / 2;
    let y = area.y + area.height.saturating_sub(popup_h) / 2;
    Rect::new(x, y, popup_w, popup_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entries() -> Vec<ListEntry> {
        vec![
            ListEntry {
                label: "输入方案".into(),
                badge: "full-pinyin".into(),
                badge_tone: Tone::Accent,
                summary: "标准全拼".into(),
                search_text: "scheme.kind".into(),
                active: true,
                detail_title: "输入方案".into(),
                detail_lines: vec![],
            },
            ListEntry {
                label: "候选框主题".into(),
                badge: "auto".into(),
                badge_tone: Tone::Normal,
                summary: "跟随系统".into(),
                search_text: "popup.theme".into(),
                active: false,
                detail_title: "候选框主题".into(),
                detail_lines: vec![],
            },
        ]
    }

    #[test]
    fn 过滤支持中文标签和隐藏英文键名() {
        let entries = sample_entries();
        assert_eq!(filter_indices(&entries, ""), vec![0, 1]);
        assert_eq!(filter_indices(&entries, "theme"), vec![1]);
        assert_eq!(filter_indices(&entries, "方案"), vec![0]);
        assert!(filter_indices(&entries, "不存在").is_empty());
    }

    #[test]
    fn 光标上下移动支持绕圈() {
        let visible = vec![0, 1, 2];
        let mut cur = 0;
        move_cursor(&visible, &mut cur, -1);
        assert_eq!(cur, 2);
        move_cursor(&visible, &mut cur, 1);
        assert_eq!(cur, 0);
    }
}
