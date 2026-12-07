//! 前端脚手架那种问答式交互：命令缺参数时问一问，带了参数就直接执行。
//!
//! 规则只有一条：**stdin/stdout 都是终端、而且参数没给全**才会问；
//! 管道、脚本、CI 里行为跟以前完全一样（缺参数就报错/按旧默认走）。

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
fn cancelled() -> Box<dyn std::error::Error> {
    "已取消（什么都没改）".into()
}

/// 命令缺参数时补问。返回补全后的参数；不需要问就原样返回。
pub fn fill_missing(args: Vec<String>) -> Result<Vec<String>> {
    // `--help` 之类是在问用法，不是在执行：别弹问答
    if !interactive() || args.iter().any(|a| a == "--help" || a == "-h") {
        return Ok(args);
    }
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        // `pliers fetch` / `pliers build` 没写种类：问一个
        Some("fetch") if crate::args::kind(rest).is_empty() => {
            let options = [
                ("pinyin", "拼音词库（27 MB）"),
                ("english", "英文词表（约 500 KB）"),
                ("all", "两个都要"),
            ];
            let index = choose("下载哪一种？", &options, 2)?.ok_or_else(cancelled)?;
            Ok(insert_kind(args, options[index].0))
        }
        Some("build") if crate::args::kind(rest).is_empty() => {
            let options = [
                ("pinyin", "下 rime-frost 语料构建（要 pliers-dict）"),
                ("english", "用词表构建（不给词表就用内置兜底）"),
                ("wubi", "用自己的码表构建五笔/郑码/仓颉"),
            ];
            let index = choose("构建哪一种？", &options, 0)?.ok_or_else(cancelled)?;
            let mut args = insert_kind(args, options[index].0);
            if options[index].0 == "wubi" {
                let file = text("码表文件路径", "")?.ok_or_else(cancelled)?;
                let file = file.trim();
                if file.is_empty() {
                    return Err("没填码表路径".into());
                }
                args.insert(2, file.to_string());
            }
            Ok(args)
        }
        // `pliers config` 什么都没写：直接进交互改配置
        Some("config") if args.len() == 1 => Ok(vec!["config".into(), "set".into()]),
        // `pliers init`（不带 --）：向导
        Some("init") if args.len() == 1 => {
            run_init()?;
            std::process::exit(0);
        }
        _ => Ok(args),
    }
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

/// 把种类插到动词后面（`fetch --force` → `fetch pinyin --force`）
fn insert_kind(mut args: Vec<String>, kind: &str) -> Vec<String> {
    args.insert(1, kind.to_string());
    args
}

/// `pliers init` 向导：方案 → 键位 → 候选数 → 写配置 → 要不要下载词库
fn run_init() -> Result<()> {
    println!("pliers 初始化向导 —— 回答几个问题，配置和词库一次装好\n");

    let schemes = [
        ("full-pinyin", "全拼"),
        ("double-pinyin", "双拼"),
        ("wubi", "五笔 / 郑码 / 仓颉（码表方案，要自己建 wubi.db）"),
    ];
    let scheme = choose("用哪种输入方案？", &schemes, 0)?.ok_or_else(cancelled)?;
    let scheme = schemes[scheme].0;

    let layout = if scheme == "double-pinyin" {
        let layouts = [
            ("flypy", "小鹤"),
            ("natural", "自然码"),
            ("mspy", "微软"),
        ];
        let index = choose("双拼键位？", &layouts, 0)?.ok_or_else(cancelled)?;
        Some(layouts[index].0)
    } else {
        None
    };

    let counts = [("5", "一页 5 个"), ("7", "一页 7 个"), ("9", "一页 9 个")];
    let count = choose("候选框一页放几个？", &counts, 1)?.ok_or_else(cancelled)?;
    let count = counts[count].0;

    // 配置文件不存在就先写一份带注释的模板，再逐项改（保留注释）
    crate::init_config(false)?;
    let path = pliers_engine::config::config_path();
    pliers_engine::config::write_setting(&path, "scheme.kind", scheme)?;
    if let Some(layout) = layout {
        pliers_engine::config::write_setting(&path, "scheme.layout", layout)?;
    }
    pliers_engine::config::write_setting(&path, "dict.max_candidates", count)?;
    println!("配置写到 {}", path.display());

    if scheme == "wubi" {
        println!("\n五笔库没有现成的下载：pliers build wubi <码表.txt>");
    } else if confirm("现在下载拼音词库吗？（约 27 MB，断了可续传）", true)? {
        crate::dict::init(&[])?;
    } else {
        println!("\n之后想装：pliers fetch pinyin");
    }

    println!("\n下一步：pliers doctor 自检，pliers 启动输入法");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 种类插在动词后面选项留在后面() {
        let args = vec!["fetch".to_string(), "--force".to_string()];
        assert_eq!(insert_kind(args, "pinyin"), ["fetch", "pinyin", "--force"]);
    }

    #[test]
    fn 非终端原样返回() {
        // 测试环境的 stdin 不是终端 —— 缺参数也不会去问
        let args = vec!["fetch".to_string()];
        if !interactive() {
            assert_eq!(fill_missing(args.clone()).unwrap(), args);
        }
    }
}
