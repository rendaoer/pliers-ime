//! TUI 全屏子页面交互组件：单选页、文本输入页、二次确认弹窗与多选页。

use std::io;

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap,
};

use super::render::{centered_rect, is_ctrl_c, render_footer, render_simple_header, wait_key};
use super::{ChoiceItem, Hotkey, ListEntry, ListPageSpec, PageEvent, Session};
use crate::ui;

impl Session {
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
                tabs: None,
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
                PageEvent::SwitchTab(_) | PageEvent::Hotkey { .. } => {}
                PageEvent::Quit => return Ok(None),
            }
        }
    }
}
