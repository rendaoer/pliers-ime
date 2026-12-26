//! 交互式终端组件：原始模式、按键读取、可滚动可过滤的选择列表、带光标编辑的行输入框。
//!
//! 延续项目的极简原则：不引入 `crossterm`/`ratatui`，用 `libc` 的 `termios`/`TIOCGWINSZ`
//! 加标准 ANSI 转义序列实现；**不进备用屏幕**，选完就把临时面板擦干净，结果自然留在滚动历史里。

use std::io::{self, IsTerminal, Read, Write};
use std::os::fd::AsRawFd;

use crate::ui;

/// 终端原始模式守卫：Drop 时自动恢复原样。
///
/// 关掉了 `ISIG`，所以 Ctrl+C 当作普通按键交给上层处理，不会在没恢复终端时把进程打死。
pub struct RawMode {
    saved: libc::termios,
}

impl RawMode {
    pub fn enable() -> io::Result<Self> {
        let fd = io::stdin().as_raw_fd();
        // SAFETY: termios 是 POD，fd 是打开的 stdin
        let mut saved: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut saved) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut raw = saved;
        raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IXON);
        // VMIN=0 + VTIME=1：read 最多等 100ms 返回 0，够把单独 Esc 和方向键序列分开
        raw.c_cc[libc::VMIN] = 0;
        raw.c_cc[libc::VTIME] = 1;
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { saved })
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let fd = io::stdin().as_raw_fd();
        // SAFETY: saved 是上面 tcgetattr 填的
        unsafe { libc::tcsetattr(fd, libc::TCSANOW, &self.saved) };
    }
}

/// 询问终端高度（行数），非终端或失败时返回 None
pub fn terminal_rows() -> Option<usize> {
    if !io::stdout().is_terminal() {
        return None;
    }
    let fd = io::stdout().as_raw_fd();
    // SAFETY: winsize 是 POD，TIOCGWINSZ 读取当前窗口尺寸
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) } == 0 && ws.ws_row > 0 {
        Some(ws.ws_row as usize)
    } else {
        None
    }
}

/// 询问终端宽度（列数），非终端或失败时返回 None
pub fn terminal_cols() -> Option<usize> {
    if !io::stdout().is_terminal() {
        return None;
    }
    let fd = io::stdout().as_raw_fd();
    // SAFETY: winsize 是 POD，TIOCGWINSZ 读取当前窗口尺寸
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) } == 0 && ws.ws_col > 0 {
        Some(ws.ws_col as usize)
    } else {
        None
    }
}

/// 把一行（可含 ANSI 颜色）截到不超过终端宽度，避免折行后「往上退 N 行」对不上而重复刷屏
pub fn fit_line(line: &str) -> String {
    let Some(cols) = terminal_cols() else {
        return line.to_string();
    };
    fit_to_width(line, cols.saturating_sub(1).max(10))
}

fn fit_to_width(line: &str, max: usize) -> String {
    if width_ansi(line) <= max {
        return line.to_string();
    }
    let mut out = String::new();
    let mut used = 0usize;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            out.push(ch);
            if chars.peek() == Some(&'[') {
                for c in chars.by_ref() {
                    out.push(c);
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        let w = if is_wide(ch) { 2 } else { 1 };
        if used + w > max.saturating_sub(1) {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push_str("…\x1b[0m");
    out
}

fn width_ansi(line: &str) -> usize {
    let mut used = 0usize;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        used += if is_wide(ch) { 2 } else { 1 };
    }
    used
}

// ---- 排版小工具（为这点需求引 unicode-width 不划算）-------------------------

/// 一个字符占几列：CJK、全角标点算两列，别的算一列
fn is_wide(ch: char) -> bool {
    matches!(ch as u32,
        0x1100..=0x115f
        | 0x2e80..=0x303e
        | 0x3041..=0x33ff
        | 0x3400..=0x4dbf
        | 0x4e00..=0x9fff
        | 0xa000..=0xa4cf
        | 0xac00..=0xd7a3
        | 0xf900..=0xfaff
        | 0xfe30..=0xfe6f
        | 0xff00..=0xff60
        | 0xffe0..=0xffe6
        | 0x20000..=0x3fffd)
}

/// 显示宽度（终端里占几列）
pub fn width(text: &str) -> usize {
    text.chars().map(|ch| if is_wide(ch) { 2 } else { 1 }).sum()
}

/// 补空格到指定显示宽度（已经够长就原样返回）
pub fn pad(text: &str, target: usize) -> String {
    let mut out = text.to_string();
    let mut current = width(text);
    while current < target {
        out.push(' ');
        current += 1;
    }
    out
}

// ---- 按键 -------------------------------------------------------------------

/// 一个按键
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Enter,
    Escape,
    Backspace,
    Delete,
    Char(char),
    /// Ctrl + 字母（Ctrl+C、Ctrl+U、Ctrl+W 等）
    Ctrl(char),
}

/// 读一个字节。超时（100ms 没动静）返回 None —— 用来判断 Esc 后面还有没有序列
fn read_byte_timeout() -> io::Result<Option<u8>> {
    let mut byte = [0u8; 1];
    loop {
        match io::stdin().read(&mut byte) {
            Ok(0) => return Ok(None),
            Ok(_) => return Ok(Some(byte[0])),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

/// 读一个字节，一直等到有为止
fn read_byte() -> io::Result<u8> {
    loop {
        if let Some(byte) = read_byte_timeout()? {
            return Ok(byte);
        }
    }
}

/// 解析 CSI 序列（已经读过 `\x1b[`）
fn read_csi() -> io::Result<Key> {
    let Some(b1) = read_byte_timeout()? else {
        return Ok(Key::Escape);
    };
    Ok(match b1 {
        b'A' => Key::Up,
        b'B' => Key::Down,
        b'C' => Key::Right,
        b'D' => Key::Left,
        b'H' => Key::Home,
        b'F' => Key::End,
        b'1'..=b'8' => {
            // 读取直到 `~` 或字母（比如 `\x1b[3~` Delete, `\x1b[5~` PgUp, `\x1b[6~` PgDn）
            let mut seq = vec![b1];
            while let Some(b) = read_byte_timeout()? {
                seq.push(b);
                if b == b'~' || b.is_ascii_alphabetic() {
                    break;
                }
                if seq.len() >= 8 {
                    break;
                }
            }
            match seq.as_slice() {
                b"1~" | b"7~" => Key::Home,
                b"3~" => Key::Delete,
                b"4~" | b"8~" => Key::End,
                b"5~" => Key::PageUp,
                b"6~" => Key::PageDown,
                _ => Key::Char('\0'),
            }
        }
        _ => Key::Char('\0'),
    })
}

/// 读一个按键（UTF-8 的多字节字符也拼回来）
pub fn read_key() -> io::Result<Key> {
    let first = read_byte()?;
    Ok(match first {
        0x1b => match read_byte_timeout()? {
            Some(b'[') => read_csi()?,
            Some(b'O') => match read_byte_timeout()? {
                Some(b'A') => Key::Up,
                Some(b'B') => Key::Down,
                Some(b'C') => Key::Right,
                Some(b'D') => Key::Left,
                Some(b'H') => Key::Home,
                Some(b'F') => Key::End,
                _ => Key::Char('\0'),
            },
            _ => Key::Escape,
        },
        b'\r' | b'\n' => Key::Enter,
        0x7f | 0x08 => Key::Backspace,
        b if b < 0x20 => Key::Ctrl((b'a' + b - 1) as char),
        b if b < 0x80 => Key::Char(b as char),
        b => {
            let extra = match b {
                0xf0..=0xf7 => 3,
                0xe0..=0xef => 2,
                _ => 1,
            };
            let mut bytes = vec![b];
            for _ in 0..extra {
                bytes.push(read_byte()?);
            }
            match std::str::from_utf8(&bytes) {
                Ok(text) => text.chars().next().map_or(Key::Escape, Key::Char),
                Err(_) => Key::Escape,
            }
        }
    })
}

// ---- 上下选的列表（支持视口滚动 + `/` 实时过滤）-----------------------------

/// 列表里的一项：`label      现在 now          options`
pub struct Item {
    pub label: String,
    pub now: String,
    pub options: String,
    /// 额外的搜索关键字（例如配置键名 `popup.theme`），不占显示列但参与 `/` 过滤
    pub search_hint: String,
    /// 当前生效的那个（值选择器里用绿点标出来）
    pub mark: bool,
}

impl Item {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            now: String::new(),
            options: String::new(),
            search_hint: String::new(),
            mark: false,
        }
    }

    /// 右边两列：现在的值 + 可选项（都没有就只显示标题）
    pub fn detail(mut self, now: impl Into<String>, options: impl Into<String>) -> Self {
        self.now = now.into();
        self.options = options.into();
        self
    }

    /// 供 `/` 过滤匹配的隐藏关键字（比如英文配置键名）
    pub fn search_hint(mut self, hint: impl Into<String>) -> Self {
        self.search_hint = hint.into();
        self
    }

    pub fn marked(mut self, mark: bool) -> Self {
        self.mark = mark;
        self
    }

    fn matches(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let q = query.to_ascii_lowercase();
        self.label.to_ascii_lowercase().contains(&q)
            || self.now.to_ascii_lowercase().contains(&q)
            || self.options.to_ascii_lowercase().contains(&q)
            || self.search_hint.to_ascii_lowercase().contains(&q)
    }
}

/// 上下选的列表：画在光标当前位置，超长自动滚动窗口，退出时把自己擦掉
pub struct Picker {
    title: String,
    items: Vec<Item>,
    /// 当前筛选后可见项的原始下标
    filtered: Vec<usize>,
    /// 光标在 `filtered` 中的位置
    cursor: usize,
    /// 视口顶部在 `filtered` 中的位置
    offset: usize,
    /// 视口最多同时显示多少项（None = 不截断）
    max_visible: Option<usize>,
    /// 是否允许按 `/` 开启实时过滤
    searchable: bool,
    /// 是否正处于 `/` 搜索输入态
    searching: bool,
    /// 当前搜索词
    query: String,
    /// 已经画了几行（擦的时候要往上退这么多行）
    drawn: usize,
    /// 额外快捷键（按下直接返回 `PickEvent::Hotkey`）与底部提示
    hotkey: Option<(char, String)>,
    /// 选中/快捷键返回时不擦除列表（便于外层原地重绘，避免闪烁）
    keep_on_exit: bool,
}

/// `Picker::run_ex` 的结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickEvent {
    /// Enter 选中（原始下标）
    Chosen(usize),
    /// 按了额外快捷键（光标所在项的原始下标）
    Hotkey(usize),
    Cancel,
}

impl Picker {
    pub fn new(title: impl Into<String>, items: Vec<Item>) -> Self {
        let filtered: Vec<usize> = (0..items.len()).collect();
        let max_visible = terminal_rows().map(|rows| rows.saturating_sub(6).clamp(5, 24));
        Self {
            title: title.into(),
            items,
            filtered,
            cursor: 0,
            offset: 0,
            max_visible,
            searchable: false,
            searching: false,
            query: String::new(),
            drawn: 0,
            hotkey: None,
            keep_on_exit: false,
        }
    }

    /// 选中或触发快捷键返回时不擦除已画列表（取消时仍正常擦除并恢复光标）
    pub fn keep_on_exit(mut self, keep: bool) -> Self {
        self.keep_on_exit = keep;
        self
    }

    /// 增加一个快捷键（如空格）及其底部说明
    pub fn with_hotkey(mut self, key: char, hint: &str) -> Self {
        self.hotkey = Some((key, hint.to_string()));
        self
    }

    /// 启用 `/` 过滤搜索（适合长列表）
    pub fn searchable(mut self, enabled: bool) -> Self {
        self.searchable = enabled;
        self
    }

    /// 显式设置视口最大可见条数（单测用）
    #[cfg(test)]
    pub fn with_max_visible(mut self, max: Option<usize>) -> Self {
        self.max_visible = max;
        self.clamp_viewport();
        self
    }

    /// 上下挪（绕圈）
    pub fn step(&mut self, delta: isize) {
        let count = self.filtered.len() as isize;
        if count == 0 {
            return;
        }
        self.cursor = (self.cursor as isize + delta).rem_euclid(count) as usize;
        self.clamp_viewport();
    }

    /// 翻页移动（不绕圈，贴边停住）
    pub fn page(&mut self, delta: isize) {
        if self.filtered.is_empty() {
            return;
        }
        let step = self.window_size().max(1) as isize;
        let max_idx = (self.filtered.len() - 1) as isize;
        self.cursor = (self.cursor as isize + delta * step).clamp(0, max_idx) as usize;
        self.clamp_viewport();
    }

    /// 直接把光标放到原始下标对应的项
    pub fn focus(&mut self, raw_index: usize) {
        if let Some(pos) = self.filtered.iter().position(|&idx| idx == raw_index) {
            self.cursor = pos;
            self.clamp_viewport();
        }
    }

    /// 应用搜索词过滤列表
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.filtered = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.matches(&self.query))
            .map(|(idx, _)| idx)
            .collect();
        self.cursor = 0;
        self.offset = 0;
        self.clamp_viewport();
    }

    fn window_size(&self) -> usize {
        match self.max_visible {
            Some(max) => max.min(self.filtered.len()),
            None => self.filtered.len(),
        }
    }

    fn clamp_viewport(&mut self) {
        let win = self.window_size();
        if win == 0 || self.filtered.len() <= win {
            self.offset = 0;
            return;
        }
        if self.cursor < self.offset {
            self.offset = self.cursor;
        } else if self.cursor >= self.offset + win {
            self.offset = self.cursor + 1 - win;
        }
        let max_offset = self.filtered.len().saturating_sub(win);
        if self.offset > max_offset {
            self.offset = max_offset;
        }
    }

    /// 某一项渲染出来长什么样（抽出来是为了能单测，不用真开终端）
    fn render(&self, raw_index: usize, selected: bool) -> String {
        let item = &self.items[raw_index];
        let arrow = if selected {
            ui::style("❯", "1;36")
        } else {
            " ".to_string()
        };
        let mark = if item.mark {
            ui::style("●", "32")
        } else {
            " ".to_string()
        };
        let label = pad(&item.label, 12);
        let label = if selected {
            ui::style(&label, "1")
        } else {
            label
        };

        let mut line = format!("{arrow} {mark} {label}");
        if !item.now.is_empty() {
            line.push(' ');
            line.push_str(&ui::style(&pad(&item.now, 18), "2"));
        }
        if !item.options.is_empty() {
            line.push(' ');
            line.push_str(&ui::style(&item.options, "2"));
        }
        line
    }

    /// 每行长什么样（第一行标题，中间列表/滚动指示，最后一行按键提示）
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "{} {}",
            ui::style("?", "1;36"),
            ui::style(&self.title, "1")
        )];
        if self.searching || !self.query.is_empty() {
            let cursor = if self.searching { "▏" } else { "" };
            lines.push(format!(
                "  {} {}{cursor} {}",
                ui::style("/", "1;36"),
                self.query,
                ui::style(
                    &format!("({}/{})", self.filtered.len(), self.items.len()),
                    "2"
                )
            ));
        }

        if self.filtered.is_empty() && !self.items.is_empty() {
            lines.push(ui::style("  （没有匹配项，按 Esc 清空搜索）", "2"));
        } else {
            let win = self.window_size();
            let end = (self.offset + win).min(self.filtered.len());
            if self.offset > 0 {
                lines.push(ui::style(&format!("  ↑ 还有 {} 项", self.offset), "2"));
            }
            for pos in self.offset..end {
                let raw_idx = self.filtered[pos];
                lines.push(self.render(raw_idx, pos == self.cursor));
            }
            if end < self.filtered.len() {
                lines.push(ui::style(
                    &format!("  ↓ 还有 {} 项", self.filtered.len() - end),
                    "2",
                ));
            }
        }

        let footer = if self.searching {
            "  输入关键词过滤 · Enter 确认 · Esc 退出过滤"
        } else if self.searchable {
            "  ↑↓/jk 选择 · / 搜索 · Enter 确认 · q 退出"
        } else {
            "  ↑↓ 选择 · Enter 确认 · q 退出"
        };
        let footer = match (&self.hotkey, self.searching) {
            (Some((key, hint)), false) => {
                let name = if *key == ' ' { "空格".to_string() } else { key.to_string() };
                format!("{footer} · {name} {hint}")
            }
            _ => footer.to_string(),
        };
        lines.push(ui::style(&footer, "2"));
        lines
    }

    fn draw(&mut self) -> io::Result<()> {
        let mut buf = String::new();
        buf.push_str("\x1b[?2026h\x1b[?25l");
        if self.drawn > 0 {
            buf.push_str(&format!("\x1b[{}A", self.drawn));
        }
        let lines = self.lines();
        for line in &lines {
            buf.push_str("\x1b[2K");
            buf.push_str(&fit_line(line));
            buf.push_str("\r\n");
        }
        buf.push_str("\x1b[J\x1b[?2026l");
        let mut out = io::stdout();
        out.write_all(buf.as_bytes())?;
        out.flush()?;
        self.drawn = lines.len();
        Ok(())
    }

    fn finish_selection(&mut self) -> io::Result<()> {
        if self.keep_on_exit {
            Ok(())
        } else {
            self.erase()
        }
    }

    /// 把自己擦掉，光标回到第一行行首
    pub fn erase(&mut self) -> io::Result<()> {
        if self.drawn > 0 {
            let mut out = io::stdout();
            write!(out, "\x1b[{}A\x1b[J\x1b[?25h", self.drawn)?;
            out.flush()?;
            self.drawn = 0;
        }
        Ok(())
    }

    /// 跑起来：返回选中的**原始下标**，取消（q / Esc / Ctrl+C）返回 None
    pub fn run(&mut self) -> io::Result<Option<usize>> {
        Ok(match self.run_ex()? {
            PickEvent::Chosen(i) => Some(i),
            _ => None,
        })
    }

    /// 同 `run`，但能区分 Enter 与额外快捷键
    pub fn run_ex(&mut self) -> io::Result<PickEvent> {
        if self.items.is_empty() {
            return Ok(PickEvent::Cancel);
        }
        self.draw()?;
        loop {
            let key = read_key()?;
            if self.searching {
                match key {
                    Key::Enter => {
                        if let Some(&raw) = self.filtered.get(self.cursor) {
                            self.finish_selection()?;
                            return Ok(PickEvent::Chosen(raw));
                        }
                    }
                    Key::Escape => {
                        self.searching = false;
                        self.set_query("");
                        self.draw()?;
                    }
                    Key::Ctrl('c') => {
                        self.erase()?;
                        return Ok(PickEvent::Cancel);
                    }
                    Key::Up => {
                        self.step(-1);
                        self.draw()?;
                    }
                    Key::Down => {
                        self.step(1);
                        self.draw()?;
                    }
                    Key::Backspace => {
                        let mut q = self.query.clone();
                        q.pop();
                        self.set_query(q);
                        self.draw()?;
                    }
                    Key::Ctrl('u') => {
                        self.set_query("");
                        self.draw()?;
                    }
                    Key::Char(ch) if ch != '\0' => {
                        let mut q = self.query.clone();
                        q.push(ch);
                        self.set_query(q);
                        self.draw()?;
                    }
                    _ => {}
                }
                continue;
            }

            match key {
                Key::Up | Key::Char('k') => {
                    self.step(-1);
                    self.draw()?;
                }
                Key::Down | Key::Char('j') => {
                    self.step(1);
                    self.draw()?;
                }
                Key::PageUp => {
                    self.page(-1);
                    self.draw()?;
                }
                Key::PageDown => {
                    self.page(1);
                    self.draw()?;
                }
                Key::Home => {
                    self.cursor = 0;
                    self.clamp_viewport();
                    self.draw()?;
                }
                Key::End => {
                    if !self.filtered.is_empty() {
                        self.cursor = self.filtered.len() - 1;
                        self.clamp_viewport();
                    }
                    self.draw()?;
                }
                Key::Char(c) if self.hotkey.as_ref().is_some_and(|(k, _)| *k == c) => {
                    if let Some(&raw) = self.filtered.get(self.cursor) {
                        self.finish_selection()?;
                        return Ok(PickEvent::Hotkey(raw));
                    }
                }
                Key::Char('/') if self.searchable => {
                    self.searching = true;
                    self.draw()?;
                }
                Key::Enter => {
                    if let Some(&raw) = self.filtered.get(self.cursor) {
                        self.finish_selection()?;
                        return Ok(PickEvent::Chosen(raw));
                    }
                }
                Key::Escape if !self.query.is_empty() => {
                    self.set_query("");
                    self.draw()?;
                }
                Key::Escape | Key::Char('q') | Key::Ctrl('c') => {
                    self.erase()?;
                    return Ok(PickEvent::Cancel);
                }
                _ => {}
            }
        }
    }
}

// ---- 一行文本编辑器（支持左右移光标、Home/End、Delete、Ctrl+U/W/K）---------

/// 单行文本编辑状态机（与终端解耦，便于单测）
#[derive(Debug, Clone)]
pub struct LineEditor {
    chars: Vec<char>,
    /// 光标位置（字符下标，0..=chars.len()）
    cursor: usize,
}

impl LineEditor {
    pub fn new(initial: &str) -> Self {
        let chars: Vec<char> = initial.chars().collect();
        let cursor = chars.len();
        Self { chars, cursor }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    /// 光标左侧文本的显示列宽（用来在终端把光标挪到正确位置）
    pub fn cursor_width(&self) -> usize {
        self.chars[..self.cursor]
            .iter()
            .map(|&ch| if is_wide(ch) { 2 } else { 1 })
            .sum()
    }

    pub fn handle(&mut self, key: Key) {
        match key {
            Key::Left => {
                self.cursor = self.cursor.saturating_sub(1);
            }
            Key::Right => {
                if self.cursor < self.chars.len() {
                    self.cursor += 1;
                }
            }
            Key::Home | Key::Ctrl('a') => {
                self.cursor = 0;
            }
            Key::End | Key::Ctrl('e') => {
                self.cursor = self.chars.len();
            }
            Key::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.chars.remove(self.cursor);
                }
            }
            Key::Delete => {
                if self.cursor < self.chars.len() {
                    self.chars.remove(self.cursor);
                }
            }
            Key::Ctrl('u') => {
                self.chars.drain(..self.cursor);
                self.cursor = 0;
            }
            Key::Ctrl('k') => {
                self.chars.truncate(self.cursor);
            }
            Key::Ctrl('w') => {
                // 跳过光标前的分隔符，再删掉前一个词或路径段
                let mut start = self.cursor;
                while start > 0 && matches!(self.chars[start - 1], ' ' | '/') {
                    start -= 1;
                }
                while start > 0 && !matches!(self.chars[start - 1], ' ' | '/') {
                    start -= 1;
                }
                self.chars.drain(start..self.cursor);
                self.cursor = start;
            }
            Key::Char(ch) if ch != '\0' => {
                self.chars.insert(self.cursor, ch);
                self.cursor += 1;
            }
            _ => {}
        }
    }
}

/// 一行文本输入，预填默认值（支持左右键、Home/End、Ctrl+U 清行、Ctrl+W 删词、Esc 取消）
pub fn input_line(title: &str, default: &str) -> io::Result<Option<String>> {
    let mut editor = LineEditor::new(default);
    let mut out = io::stdout();
    writeln!(
        out,
        "{} {}  {}",
        ui::style("?", "1;36"),
        ui::style(title, "1"),
        ui::style("（Enter 确认 · Esc 取消 · ←→ 移动 · Ctrl+U 清空）", "2")
    )?;
    write!(out, "\x1b[?25h")?;
    let prompt_width = 2; // "❯ " 占两列
    loop {
        let text = editor.text();
        let col = prompt_width + editor.cursor_width() + 1; // ANSI 列号从 1 开始
        write!(out, "\r\x1b[2K{} {text}\x1b[{col}G", ui::style("❯", "1;36"))?;
        out.flush()?;
        match read_key()? {
            Key::Enter => {
                write!(out, "\r\n")?;
                out.flush()?;
                return Ok(Some(editor.text()));
            }
            Key::Escape | Key::Ctrl('c') => {
                write!(out, "\r\n")?;
                out.flush()?;
                return Ok(None);
            }
            other => editor.handle(other),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn 超宽行被截断且保留颜色码() {
        let line = format!("\x1b[1m{}\x1b[0m", "很长的一行".repeat(20));
        let fitted = fit_to_width(&line, 20);
        assert!(width_ansi(&fitted) <= 20, "{}", width_ansi(&fitted));
        assert!(fitted.ends_with("…\x1b[0m"));
        assert_eq!(fit_to_width("短行", 20), "短行");
    }

    use super::*;

    fn picker() -> Picker {
        Picker::new(
            "改哪个？",
            vec![
                Item::new("甲").detail("1", "1 / 2").search_hint("alpha"),
                Item::new("乙").detail("2", "1 / 2").search_hint("beta"),
                Item::new("丙").search_hint("gamma"),
            ],
        )
        .with_max_visible(None)
    }

    /// 现在选中的是第几项（看谁带箭头）
    fn cursor_of(list: &Picker) -> usize {
        list.lines()
            .iter()
            .position(|line| line.contains('❯'))
            .expect("总得有一项是选中的")
            - 1
    }

    #[test]
    fn 选中项带箭头其他不带() {
        let list = picker();
        let lines = list.lines();
        assert_eq!(lines.len(), 5, "标题 + 三项 + 提示：{lines:?}");
        assert!(lines[0].contains("改哪个？"), "{:?}", lines[0]);
        assert!(lines[1].contains('❯'), "{:?}", lines[1]);
        assert!(!lines[2].contains('❯'), "{:?}", lines[2]);
        assert!(lines[4].contains("Enter"), "{:?}", lines[4]);
    }

    #[test]
    fn 上下挪是绕圈的() {
        let mut list = picker();
        list.step(-1);
        assert_eq!(cursor_of(&list), 2, "从第一个往上 = 最后一个");
        list.step(1);
        assert_eq!(cursor_of(&list), 0);
        list.step(1);
        assert_eq!(cursor_of(&list), 1);
    }

    #[test]
    fn 可以指定停在哪一项() {
        let mut list = picker();
        list.focus(2);
        assert_eq!(cursor_of(&list), 2);
        list.focus(99);
        assert_eq!(cursor_of(&list), 2);
    }

    #[test]
    fn 空列表不会崩() {
        let mut list = Picker::new("空的", Vec::new()).with_max_visible(None);
        list.step(1);
        assert_eq!(list.lines().len(), 2, "标题 + 提示");
    }

    #[test]
    fn 视口滚动在矮终端不撑爆() {
        let items = (0..10).map(|i| Item::new(format!("项{i}"))).collect();
        let mut list = Picker::new("长列表", items).with_max_visible(Some(3));
        let lines = list.lines();
        assert!(lines.iter().any(|l| l.contains("↓ 还有 7 项")), "{lines:?}");
        // 往下挪 5 格，视口跟随滚动，上下指示器都出现
        for _ in 0..5 {
            list.step(1);
        }
        let lines = list.lines();
        assert!(lines.iter().any(|l| l.contains("↑ 还有")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("↓ 还有")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("❯") && l.contains("项5")));
    }

    #[test]
    fn 关键词过滤同时匹配标签和隐藏键名() {
        let mut list = picker().searchable(true);
        list.set_query("beta");
        let lines = list.lines();
        assert!(lines.iter().any(|l| l.contains("乙")), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains("甲")), "{lines:?}");

        list.set_query("notfound");
        assert!(list.lines().iter().any(|l| l.contains("没有匹配项")));
    }

    #[test]
    fn 中文按两列对齐() {
        assert_eq!(width("abc"), 3);
        assert_eq!(width("双拼"), 4);
        assert_eq!(pad("双拼", 6), "双拼  ");
        assert_eq!(width(&pad("输入方案", 12)), 12);
        assert_eq!(width(&pad("一页候选数", 12)), 12);
        assert_eq!(pad("abcdef", 3), "abcdef");
    }

    #[test]
    fn 当前值带绿点() {
        let list = Picker::new(
            "值",
            vec![
                Item::new("natural"),
                Item::new("flypy").marked(true),
                Item::new("none"),
            ],
        )
        .with_max_visible(None);
        let lines = list.lines();
        assert!(lines[2].contains('●'), "自己那项该有标记：{:?}", lines[2]);
        assert!(!lines[1].contains('●'), "{:?}", lines[1]);
    }

    #[test]
    fn 行编辑器支持光标移动与快捷键() {
        let mut ed = LineEditor::new("/home/dao/pinyin.db");
        ed.handle(Key::Ctrl('w'));
        assert_eq!(ed.text(), "/home/dao/");
        ed.handle(Key::Home);
        ed.handle(Key::Right);
        ed.handle(Key::Char('X'));
        assert_eq!(ed.text(), "/Xhome/dao/");
        ed.handle(Key::Backspace);
        assert_eq!(ed.text(), "/home/dao/");
        ed.handle(Key::End);
        ed.handle(Key::Ctrl('u'));
        assert_eq!(ed.text(), "");

        let mut zh = LineEditor::new("你好");
        assert_eq!(zh.cursor_width(), 4);
        zh.handle(Key::Left);
        assert_eq!(zh.cursor_width(), 2);
        zh.handle(Key::Delete);
        assert_eq!(zh.text(), "你");
    }
}
