//! TUI 页面布局渲染、过滤匹配与终端键盘事件辅助。

use std::io;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::{Frame, Terminal};

use super::{DetailLine, ListEntry, ListNav, ListPageSpec};
use crate::ui;

// ---- 内部渲染与事件辅助 ------------------------------------------------------

pub(super) fn render_simple_header(frame: &mut Frame, area: Rect, title: &str, subtitle: &str) {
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
        Span::styled(
            format!("  {subtitle}"),
            Style::default().fg(Color::DarkGray),
        ),
    ]);
    frame.render_widget(Paragraph::new(line).block(block), area);
}

pub(super) fn render_footer(frame: &mut Frame, area: Rect, text: &str) {
    let para = Paragraph::new(Line::from(Span::styled(
        format!(" {text}"),
        Style::default().fg(Color::DarkGray),
    )));
    frame.render_widget(para, area);
}

/// 供离线预览截图（`examples/dump_tui`）使用：将列表页渲染到内存 `ratatui::buffer::Buffer`
pub(crate) fn render_list_page_buffer(
    spec: &ListPageSpec<'_>,
    nav: &mut ListNav,
    width: u16,
    height: u16,
) -> ratatui::buffer::Buffer {
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("TestBackend init");
    let visible = nav.visible(spec.entries);
    let mut state = ListState::default();
    let selected = *nav.cursor();
    state.select(visible.iter().position(|&idx| idx == selected));
    terminal
        .draw(|frame| render_list_page(frame, spec, &visible, &mut state, nav))
        .expect("TestBackend draw");
    terminal.backend().buffer().clone()
}

fn group_bar(nav: &ListNav, width: u16) -> Line<'static> {
    let active_style = Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::BOLD);
    if nav.filtering() {
        return Line::styled(" 全局搜索", active_style);
    }
    let mut spans = vec![Span::raw(" ←→ ")];
    for (name, active) in nav.labels() {
        spans.push(if active {
            Span::styled(format!("[{name}]"), active_style)
        } else {
            Span::styled(format!(" {name} "), Style::default().fg(Color::Gray))
        });
    }
    let line = Line::from(spans);
    if line.width() > usize::from(width) {
        return Line::styled(format!(" ← {} → ", nav.active_name()), active_style);
    }
    line
}

fn fit_value(value: &str, width: usize) -> String {
    if ui::width(value) <= width {
        return value.to_string();
    }
    let mut short = String::new();
    for c in value.chars() {
        short.push(c);
        if ui::width(&short) >= width {
            short.pop();
            break;
        }
    }
    if width > 0 {
        short.push('…');
    }
    short
}

pub(super) fn render_list_page(
    frame: &mut Frame,
    spec: &ListPageSpec<'_>,
    visible: &[usize],
    state: &mut ListState,
    nav: &ListNav,
) {
    let searching = nav.searching;
    let query = nav.query.as_str();
    let grouped = nav.grouped();
    let area = frame.area();
    let has_tabs = spec.tabs.is_some();
    let header_height = 4 + u16::from(spec.feedback.is_some()) + u16::from(has_tabs);
    let search_height = if nav.filtering() { 3 } else { 0 };

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(header_height),
            Constraint::Length(search_height),
            Constraint::Min(6),
            Constraint::Length(1),
        ])
        .split(area);

    let mut header_lines = Vec::with_capacity(4);
    if let Some((tabs, active)) = spec.tabs {
        let mut tab_spans = vec![Span::raw(" ")];
        for (i, label) in tabs.iter().enumerate() {
            if i > 0 {
                tab_spans.push(Span::styled("  ", Style::default().fg(Color::DarkGray)));
            }
            let text = format!(" {} {} ", i + 1, label);
            if i == active {
                tab_spans.push(Span::styled(
                    text,
                    Style::default()
                        .bg(Color::Cyan)
                        .fg(Color::Black)
                        .add_modifier(Modifier::BOLD),
                ));
            } else {
                tab_spans.push(Span::styled(text, Style::default().fg(Color::Gray)));
            }
        }
        header_lines.push(Line::from(tab_spans));
    }
    if grouped {
        header_lines.push(Line::from(vec![
            Span::styled(
                format!(" {}", spec.subtitle),
                Style::default().fg(Color::Yellow),
            ),
            Span::styled(
                format!("   {}", spec.status_line),
                Style::default().fg(Color::Gray),
            ),
        ]));
        header_lines.push(group_bar(nav, area.width.saturating_sub(2)));
    } else {
        header_lines.push(Line::from(vec![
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
        ]));
        header_lines.push(Line::from(Span::styled(
            format!(" {}", spec.status_line),
            Style::default().fg(Color::Gray),
        )));
    }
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
        let search_border = if searching {
            Color::Yellow
        } else {
            Color::DarkGray
        };
        let search_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(search_border))
            .title(format!(
                " 搜索（匹配 {}/{}） ",
                visible.len(),
                spec.entries.len()
            ));
        let text = if searching {
            format!(" /{query}▏")
        } else {
            format!(" /{query}（按 Esc 清空）")
        };
        frame.render_widget(Paragraph::new(text).block(search_block), outer[1]);
    }

    let wide = outer[2].width >= if grouped { 76 } else { 92 };
    let list_percent = if grouped { 44 } else { 56 };
    let body = if wide {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(list_percent),
                Constraint::Percentage(100 - list_percent),
            ])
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
            if grouped {
                // 两格边框、两格光标和一格右侧留白。过长的值在详情中完整显示。
                let available = usize::from(body[0].width.saturating_sub(5));
                let label_w = ui::width(&e.label);
                let badge = fit_value(&e.badge, available.saturating_sub(label_w + 1));
                let line = Line::from(vec![
                    Span::raw(ui::pad(
                        &e.label,
                        available.saturating_sub(ui::width(&badge)),
                    )),
                    Span::styled(badge, Style::default().fg(e.badge_tone.color())),
                ]);
                return ListItem::new(line);
            }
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
                spans.push(Span::styled(
                    &e.summary,
                    Style::default().fg(Color::DarkGray),
                ));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();

    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Cyan))
        .title(Span::styled(
            if grouped && !nav.filtering() {
                format!(" {} · {} 项 ", nav.active_name(), visible.len())
            } else if grouped {
                " 全部分类 ".to_string()
            } else {
                format!(" {} ", spec.list_title)
            },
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

    if grouped {
        let hints = if searching {
            "输入名称或配置键搜索全部分类   ↑↓ 选择   Enter 确认   Esc 取消"
        } else if !query.is_empty() {
            "↑↓ 选择   Enter 编辑   Space 切换   / 修改搜索   Esc 返回分类"
        } else if area.width < 72 {
            "←→ 分类  ↑↓ 选择  Enter 编辑  / 搜索  q 退出"
        } else {
            "←→ 分类  ↑↓ 选择  Enter 编辑  Space 切换  / 全局搜索  Tab 切页  q 退出"
        };
        render_footer(frame, outer[3], hints);
        return;
    }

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
    if let Some((tabs, _)) = spec.tabs
        && tabs.len() > 1
    {
        hints.push(format!("Tab/1-{} 切页", tabs.len()));
    }
    hints.push("Esc/q 退出".to_string());

    render_footer(frame, outer[3], &hints.join("  ·  "));
}

pub(super) fn filter_indices(entries: &[ListEntry], query: &str) -> Vec<usize> {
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

pub(super) fn move_cursor(visible: &[usize], cursor: &mut usize, delta: isize) {
    if visible.is_empty() {
        return;
    }
    let pos = visible.iter().position(|&i| i == *cursor).unwrap_or(0) as isize;
    let len = visible.len() as isize;
    let next = (pos + delta).rem_euclid(len) as usize;
    *cursor = visible[next];
}

pub(super) fn wait_key() -> io::Result<KeyEvent> {
    loop {
        if event::poll(Duration::from_millis(200))?
            && let Event::Key(key) = event::read()?
            && matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
        {
            return Ok(key);
        }
    }
}

pub(super) fn is_ctrl_c(key: KeyEvent) -> bool {
    key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)
}

pub(super) fn centered_rect(percent_x: u16, height: u16, area: Rect) -> Rect {
    let popup_w = (area.width.saturating_mul(percent_x) / 100)
        .max(44)
        .min(area.width);
    let popup_h = height.min(area.height);
    let x = area.x + area.width.saturating_sub(popup_w) / 2;
    let y = area.y + area.height.saturating_sub(popup_h) / 2;
    Rect::new(x, y, popup_w, popup_h)
}
