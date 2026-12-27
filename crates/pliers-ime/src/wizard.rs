//! 终端交互问答工具：选择、确认、文本输入，以及 `doctor` 失败后的快速修复引导。
//!
//! 规则：**stdin/stdout 都是终端**才触发交互；管道、脚本、CI 里绝不弹窗阻塞。

use std::io::{self, IsTerminal};

use crate::pick::{self, Item, Picker, RawMode};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// 能不能弹交互（两头都得是终端）
pub fn interactive() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// 上下选一个：`options` 是 (值, 说明)；Esc / q / Ctrl+C 取消返回 None
pub fn choose(title: &str, options: &[(&str, &str)], start: usize) -> Result<Option<usize>> {
    let items = options
        .iter()
        .map(|(value, note)| Item::new(*value).detail("", *note))
        .collect();
    let mut picker = Picker::new(title, items);
    picker.focus(start);
    let _raw = RawMode::enable()?;
    Ok(picker.run()?)
}

/// 多选勾选器：`options` 是 `(值, 说明, 默认勾选)`；
/// `↑↓/jk` 移动、`空格` 勾选/取消、`a` 全选/全不选、`Enter` 确认、`Esc/q/Ctrl+C` 取消返回 None
pub fn choose_many(title: &str, options: &[(&str, &str, bool)]) -> Result<Option<Vec<usize>>> {
    Ok(match choose_many_ex(title, options, &[], 0)? {
        ManyOutcome::Done(v) => Some(v),
        _ => None,
    })
}

/// `choose_many_ex` 的结果
pub enum ManyOutcome {
    /// Enter 确认，返回勾选的下标
    Done(Vec<usize>),
    /// 按下了动作快捷键：小写作用于光标项（`all=false`），大写作用于全部（`all=true`）
    Action {
        key: char,
        all: bool,
        cursor: usize,
    },
    Cancel,
}

/// 带动作快捷键的多选勾选器；`actions` 是 `(小写键, 说明)`，说明会显示在底部提示里
pub fn choose_many_ex(
    title: &str,
    options: &[(&str, &str, bool)],
    actions: &[(char, &str)],
    start: usize,
) -> Result<ManyOutcome> {
    use std::io::Write;
    if options.is_empty() {
        return Ok(ManyOutcome::Done(Vec::new()));
    }
    let mut checked: Vec<bool> = options.iter().map(|(_, _, on)| *on).collect();
    let mut cursor: usize = start.min(options.len() - 1);
    let _raw = RawMode::enable()?;
    let mut out = io::stdout();
    let mut rendered_lines = 0usize;

    let draw = |out: &mut io::Stdout,
                checked: &[bool],
                cursor: usize,
                rendered_lines: &mut usize|
     -> io::Result<()> {
        let mut buf = String::from("\x1b[?2026h");
        if *rendered_lines > 0 {
            buf.push_str(&format!("\x1b[{}A", *rendered_lines));
        }
        let mut lines = vec![format!(
            "{} {}",
            crate::ui::style("?", "1;36"),
            crate::ui::style(title, "1")
        )];
        for (i, (value, note, _)) in options.iter().enumerate() {
            let arrow = if i == cursor {
                crate::ui::style("❯", "1;36")
            } else {
                " ".to_string()
            };
            let box_mark = if checked[i] {
                crate::ui::style("[x]", "32")
            } else {
                crate::ui::style("[ ]", "2")
            };
            let label = pick::pad(value, 14);
            let label = if i == cursor {
                crate::ui::style(&label, "1")
            } else {
                label
            };
            let detail = crate::ui::style(note, "2");
            lines.push(format!("{arrow} {box_mark} {label} {detail}"));
        }
        lines.push(crate::ui::style(
            if actions.is_empty() {
                "  ↑↓/jk 移动 · 空格 勾选 · a 全选/取消 · Enter 确认 · Esc/q 取消"
            } else {
                "  ↑↓/jk 移动 · Enter/Esc/q 退出"
            },
            "2",
        ));
        if !actions.is_empty() {
            let keys: Vec<String> = actions
                .iter()
                .map(|(k, d)| {
                    if *k == ' ' {
                        format!("空格 {d}")
                    } else {
                        format!("{k} {d}")
                    }
                })
                .collect();
            lines.push(crate::ui::style(
                &format!("  {}（大写=全部）", keys.join(" · ")),
                "2",
            ));
        }
        for line in &lines {
            buf.push_str(&pick::fit_line(line));
            buf.push_str("\x1b[K\r\n");
        }
        buf.push_str("\x1b[J\x1b[?2026l");
        out.write_all(buf.as_bytes())?;
        out.flush()?;
        *rendered_lines = lines.len();
        Ok(())
    };

    let clear = |out: &mut io::Stdout, rendered_lines: usize| -> io::Result<()> {
        if rendered_lines > 0 {
            write!(out, "\x1b[{rendered_lines}A\x1b[J")?;
            out.flush()?;
        }
        Ok(())
    };

    draw(&mut out, &checked, cursor, &mut rendered_lines)?;
    loop {
        match pick::read_key()? {
            pick::Key::Up | pick::Key::Char('k') => {
                cursor = cursor.checked_sub(1).unwrap_or(options.len() - 1);
            }
            pick::Key::Down | pick::Key::Char('j') => {
                cursor = (cursor + 1) % options.len();
            }
            pick::Key::Char(' ') if !actions.iter().any(|(k, _)| *k == ' ') => {
                checked[cursor] = !checked[cursor];
            }
            pick::Key::Char('a') => {
                let all_on = checked.iter().all(|&on| on);
                checked.fill(!all_on);
            }
            pick::Key::Enter => {
                clear(&mut out, rendered_lines)?;
                let picked: Vec<usize> = checked
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &on)| on.then_some(i))
                    .collect();
                return Ok(ManyOutcome::Done(picked));
            }
            pick::Key::Escape | pick::Key::Char('q') | pick::Key::Ctrl('c') => {
                clear(&mut out, rendered_lines)?;
                return Ok(ManyOutcome::Cancel);
            }
            pick::Key::Char(c) if actions.iter().any(|(k, _)| *k == c.to_ascii_lowercase()) => {
                clear(&mut out, rendered_lines)?;
                return Ok(ManyOutcome::Action {
                    key: c.to_ascii_lowercase(),
                    all: c.is_ascii_uppercase(),
                    cursor,
                });
            }
            _ => continue,
        }
        draw(&mut out, &checked, cursor, &mut rendered_lines)?;
    }
}

/// 是/否确认（默认项由 `default_yes` 决定）
pub fn confirm(title: &str, default_yes: bool) -> Result<bool> {
    let options = [("是", ""), ("否", "")];
    let start = if default_yes { 0 } else { 1 };
    Ok(choose(title, &options, start)? == Some(0))
}

/// 一行文本输入（预填默认值）
pub fn text(title: &str, default: &str) -> Result<Option<String>> {
    let _raw = RawMode::enable()?;
    Ok(pick::input_line(title, default)?)
}

/// 取消时统一的说法（退出码仍是 1，脚本能看出来没做完）
pub fn cancelled() -> Box<dyn std::error::Error> {
    "已取消（什么都没改）".into()
}

/// `pliers doctor` 发现问题后：终端里、拼音词库缺了，就问一句要不要现在装
pub fn offer_fix() -> Result<()> {
    if !interactive() {
        return Ok(());
    }
    let config = pliers_engine::Config::load().unwrap_or_default();
    let is_wubi = matches!(config.scheme, pliers_engine::SchemeConfig::Wubi { .. });
    if is_wubi || config.active_dict_path().exists() || !config.active_pinyin_packs().is_empty() {
        return Ok(());
    }
    println!();
    if confirm("拼音词库还没装，现在安装默认万象词库吗？", true)? {
        crate::dict_cmd::install_pack_for_init(&config, "cn-wanxiang", false, false, None)?;
    }
    Ok(())
}
