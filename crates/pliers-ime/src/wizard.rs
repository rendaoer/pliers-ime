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
    if is_wubi || config.active_dict_path().exists() {
        return Ok(());
    }
    println!();
    if confirm("拼音词库还没装，现在下载吗？（约 27 MB）", true)? {
        crate::fetch::command(&["pinyin".to_string()])?;
    }
    Ok(())
}
