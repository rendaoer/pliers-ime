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
use ratatui::widgets::ListState;

use super::render::{filter_indices, is_ctrl_c, move_cursor, render_list_page, wait_key};
use super::{ListEntry, ListPageSpec, PageEvent};
use crate::ui;

static PANIC_HOOK_ONCE: Once = Once::new();

struct Group {
    name: &'static str,
    rows: Vec<usize>,
    cursor: usize,
}

/// 光标始终使用原列表索引。搜索有独立光标，退出搜索时还原原分类和位置。
#[derive(Default)]
pub struct ListNav {
    groups: Vec<Group>,
    active: usize,
    pub(super) query: String,
    pub(super) searching: bool,
    cursor: usize,
}

impl ListNav {
    pub fn add_group(&mut self, name: &'static str, rows: Vec<usize>) {
        self.groups.push(Group {
            name,
            cursor: rows[0],
            rows,
        });
    }

    pub(super) fn grouped(&self) -> bool {
        !self.groups.is_empty()
    }

    pub(super) fn active_name(&self) -> &str {
        self.groups[self.active].name
    }

    pub(super) fn labels(&self) -> impl Iterator<Item = (&'static str, bool)> + '_ {
        self.groups
            .iter()
            .enumerate()
            .map(|(i, g)| (g.name, i == self.active))
    }

    pub(super) fn filtering(&self) -> bool {
        self.searching || !self.query.is_empty()
    }

    pub(super) fn visible(&self, entries: &[ListEntry]) -> Vec<usize> {
        if !self.filtering()
            && let Some(group) = self.groups.get(self.active)
        {
            return group.rows.clone();
        }
        filter_indices(entries, &self.query)
    }

    pub(super) fn cursor(&mut self) -> &mut usize {
        if !self.filtering()
            && let Some(group) = self.groups.get_mut(self.active)
        {
            return &mut group.cursor;
        }
        &mut self.cursor
    }

    pub(super) fn switch(&mut self, delta: isize) {
        self.query.clear();
        self.active =
            (self.active as isize + delta).rem_euclid(self.groups.len() as isize) as usize;
    }
}

/// 全屏 TUI 终端会话守卫：Drop 时自动还原原始模式与主屏幕
pub struct Session {
    pub(super) terminal: Terminal<CrosstermBackend<Stdout>>,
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
        let mut nav = ListNav {
            cursor: *cursor,
            ..ListNav::default()
        };
        let event = self.run_grouped_page(spec, &mut nav)?;
        *cursor = nav.cursor;
        Ok(event)
    }

    pub fn run_grouped_page(
        &mut self,
        spec: &ListPageSpec<'_>,
        nav: &mut ListNav,
    ) -> io::Result<PageEvent> {
        let mut state = ListState::default();
        let cursor = nav.cursor();
        *cursor = (*cursor).min(spec.entries.len().saturating_sub(1));

        loop {
            let visible = nav.visible(spec.entries);
            let cursor = nav.cursor();
            let selected_pos = if visible.is_empty() {
                None
            } else {
                let pos = visible.iter().position(|&i| i == *cursor).unwrap_or(0);
                *cursor = visible[pos];
                Some(pos)
            };
            state.select(selected_pos);

            self.terminal.draw(|frame| {
                render_list_page(frame, spec, &visible, &mut state, nav);
            })?;

            let key = wait_key()?;
            if is_ctrl_c(key) {
                return Ok(PageEvent::Quit);
            }

            if nav.searching {
                match key.code {
                    KeyCode::Esc => {
                        nav.searching = false;
                        nav.query.clear();
                    }
                    KeyCode::Enter => {
                        nav.searching = false;
                    }
                    KeyCode::Backspace => {
                        nav.query.pop();
                    }
                    KeyCode::Up => move_cursor(&visible, nav.cursor(), -1),
                    KeyCode::Down => move_cursor(&visible, nav.cursor(), 1),
                    KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                        nav.query.push(c);
                    }
                    _ => {}
                }
                continue;
            }

            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {
                    if !nav.query.is_empty() {
                        nav.query.clear();
                    } else {
                        return Ok(PageEvent::Quit);
                    }
                }
                KeyCode::Up | KeyCode::Char('k') => move_cursor(&visible, nav.cursor(), -1),
                KeyCode::Down | KeyCode::Char('j') => move_cursor(&visible, nav.cursor(), 1),
                KeyCode::PageUp => move_cursor(&visible, nav.cursor(), -8),
                KeyCode::PageDown => move_cursor(&visible, nav.cursor(), 8),
                KeyCode::Home => {
                    if let Some(&first) = visible.first() {
                        *nav.cursor() = first;
                    }
                }
                KeyCode::End => {
                    if let Some(&last) = visible.last() {
                        *nav.cursor() = last;
                    }
                }
                KeyCode::Left | KeyCode::Right if nav.grouped() => {
                    nav.switch(if key.code == KeyCode::Left { -1 } else { 1 });
                }
                KeyCode::Char('/') if spec.searchable => {
                    nav.searching = true;
                }
                KeyCode::Enter => {
                    if !visible.is_empty() {
                        return Ok(PageEvent::Select(*nav.cursor()));
                    }
                }
                KeyCode::Tab if spec.tabs.is_some() => {
                    let (tabs, active) = spec.tabs.unwrap();
                    if !tabs.is_empty() {
                        return Ok(PageEvent::SwitchTab((active + 1) % tabs.len()));
                    }
                }
                KeyCode::BackTab if spec.tabs.is_some() => {
                    let (tabs, active) = spec.tabs.unwrap();
                    if !tabs.is_empty() {
                        return Ok(PageEvent::SwitchTab((active + tabs.len() - 1) % tabs.len()));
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
                                index: *nav.cursor(),
                            });
                        }
                    } else if let Some((tabs, active)) = spec.tabs
                        && let Some(digit) = c.to_digit(10)
                        && digit >= 1
                        && (digit as usize) <= tabs.len()
                    {
                        let target = (digit - 1) as usize;
                        if target != active {
                            return Ok(PageEvent::SwitchTab(target));
                        }
                    }
                }
                _ => {}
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
