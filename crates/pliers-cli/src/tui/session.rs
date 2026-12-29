//! 全屏 TUI 终端会话生命周期与交互页面循环（列表页、单选、多选、输入、确认弹窗）。

use std::io::{self, Stdout};
use std::sync::Once;

use crossterm::event::{KeyCode, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap,
};

use super::render::{
    centered_rect, filter_indices, is_ctrl_c, move_cursor, render_footer, render_list_page,
    render_simple_header, wait_key,
};
use super::{ChoiceItem, Hotkey, ListEntry, ListPageSpec, PageEvent};
use crate::ui;

static PANIC_HOOK_ONCE: Once = Once::new();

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
    pub fn suspend<T, F: FnOnce() -> T>(
        &mut self,
        pause_before_resume: bool,
        f: F,
    ) -> io::Result<T> {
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
                        let desc =
                            Span::styled(format!("  {}", c.desc), Style::default().fg(Color::Gray));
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
                PageEvent::Hotkey {
                    key: ' ', index, ..
                } => {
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
