//! 严格的命令行参数解析器。
//!
//! 每个子命令声明自己接受哪些选项（[`FlagSpec`]），解析器负责：
//! * 长选项（`--force` / `--url=X` / `--url X`）和短选项（`-f` / `-u X`）
//! * 子命令级 `-h` / `--help` 统一识别
//! * `--` 之后全部当位置参数（允许文件名以 `-` 开头）
//! * 拒绝未知选项并给出拼写建议（不再静默吞掉 `--forse` 之类拼错的选项）

use std::collections::BTreeMap;

use crate::ui;

/// 一个选项的定义
#[derive(Debug, Clone, Copy)]
pub struct FlagSpec {
    /// 长选项名（不含 `--`，如 `"force"`）
    pub long: &'static str,
    /// 可选短选项（不含 `-`，如 `Some('f')`）
    pub short: Option<char>,
    /// 是否带值（true = `--url <值>`，false = 开关）
    pub takes_value: bool,
}

impl FlagSpec {
    pub const fn switch(long: &'static str, short: Option<char>) -> Self {
        Self {
            long,
            short,
            takes_value: false,
        }
    }

    pub const fn value(long: &'static str, short: Option<char>) -> Self {
        Self {
            long,
            short,
            takes_value: true,
        }
    }
}

/// 解析好的子命令参数
#[derive(Debug, Default)]
pub struct Parsed {
    /// 用户敲了 `-h` / `--help`
    pub help: bool,
    /// 所有位置参数（按出现顺序）
    pub positional: Vec<String>,
    /// 命中的开关（key 是长选项名）
    switches: Vec<&'static str>,
    /// 带值选项（key 是长选项名，重复给时以最后一个为准）
    values: BTreeMap<&'static str, String>,
}

impl Parsed {
    /// 解析一个子命令的参数。`cmd` 用于报错里提示 `pliers <cmd> --help`
    pub fn parse(args: &[String], specs: &[FlagSpec], cmd: &str) -> Result<Self, String> {
        let mut out = Self::default();
        let mut iter = args.iter().peekable();
        let mut raw_only = false;

        while let Some(arg) = iter.next() {
            if raw_only {
                out.positional.push(arg.clone());
                continue;
            }
            if arg == "--" {
                raw_only = true;
                continue;
            }
            if arg == "-h" || arg == "--help" {
                out.help = true;
                continue;
            }
            if let Some(long_part) = arg.strip_prefix("--") {
                let (name, inline) = match long_part.split_once('=') {
                    Some((k, v)) => (k, Some(v)),
                    None => (long_part, None),
                };
                let Some(spec) = specs.iter().find(|s| s.long == name) else {
                    return Err(unknown_flag_err(arg, name, specs, cmd));
                };
                if spec.takes_value {
                    let val = match inline {
                        Some(v) => v.to_string(),
                        None => iter
                            .next()
                            .cloned()
                            .ok_or_else(|| format!("选项 --{} 后面要跟一个值", spec.long))?,
                    };
                    out.values.insert(spec.long, val);
                } else {
                    if inline.is_some() {
                        return Err(format!("选项 --{} 是开关，不需要赋值", spec.long));
                    }
                    if !out.switches.contains(&spec.long) {
                        out.switches.push(spec.long);
                    }
                }
                continue;
            }
            if arg.starts_with('-') && arg.len() > 1 {
                let chars: Vec<char> = arg[1..].chars().collect();
                if chars.len() == 1 {
                    let ch = chars[0];
                    let Some(spec) = specs.iter().find(|s| s.short == Some(ch)) else {
                        return Err(unknown_short_err(ch, cmd));
                    };
                    if spec.takes_value {
                        let val = iter
                            .next()
                            .cloned()
                            .ok_or_else(|| format!("选项 -{ch}（--{}）后面要跟一个值", spec.long))?;
                        out.values.insert(spec.long, val);
                    } else if !out.switches.contains(&spec.long) {
                        out.switches.push(spec.long);
                    }
                    continue;
                }
                // 组合短开关（如 `-fy`）
                for ch in chars {
                    if ch == 'h' {
                        out.help = true;
                        continue;
                    }
                    let Some(spec) = specs.iter().find(|s| s.short == Some(ch)) else {
                        return Err(unknown_short_err(ch, cmd));
                    };
                    if spec.takes_value {
                        return Err(format!(
                            "选项 -{ch}（--{}）需要跟一个值，请单独写",
                            spec.long
                        ));
                    }
                    if !out.switches.contains(&spec.long) {
                        out.switches.push(spec.long);
                    }
                }
                continue;
            }
            out.positional.push(arg.clone());
        }
        Ok(out)
    }

    pub fn has(&self, long: &str) -> bool {
        self.switches.contains(&long)
    }

    pub fn value(&self, long: &str) -> Option<&str> {
        self.values.get(long).map(String::as_str)
    }

    pub fn at(&self, index: usize) -> Option<&str> {
        self.positional.get(index).map(String::as_str)
    }

    pub fn kind(&self) -> &str {
        self.at(0).unwrap_or("")
    }

    /// 检查是否有多余位置参数
    pub fn ensure_max_positional(&self, max: usize, cmd: &str) -> Result<(), String> {
        if self.positional.len() > max {
            let extra = &self.positional[max];
            return Err(format!(
                "多余的参数 {extra:?}（运行 `pliers {cmd} --help` 查看用法）"
            ));
        }
        Ok(())
    }
}

fn unknown_flag_err(raw: &str, name: &str, specs: &[FlagSpec], cmd: &str) -> String {
    let names: Vec<&str> = specs.iter().map(|s| s.long).collect();
    let guess = ui::suggest(name, &names, 2)
        .map(|s| format!("，你是不是想输 `--{s}`"))
        .unwrap_or_default();
    let help_cmd = if cmd.is_empty() {
        "pliers --help".to_string()
    } else {
        format!("pliers {cmd} --help")
    };
    format!("不认识的选项 {raw:?}{guess}（运行 `{help_cmd}` 查看可用选项）")
}

fn unknown_short_err(ch: char, cmd: &str) -> String {
    let help_cmd = if cmd.is_empty() {
        "pliers --help".to_string()
    } else {
        format!("pliers {cmd} --help")
    };
    format!("不认识的选项 `-{ch}`（运行 `{help_cmd}` 查看可用选项）")
}

/// 全局选项：出现在命令前或命令后的 `--config` / `--socket`（及运行期标志）。
/// 提取后返回 `(剩余参数, GlobalFlags)`。
///
/// 注意：只提取明确属于全局的 `--config`/`-c` 与 `--socket`，其余全部交给各子命令自己严格校验，
/// 避免误吞子命令的选项或位置参数。
#[derive(Debug, Default)]
pub struct GlobalFlags {
    pub config: Option<String>,
    pub socket: Option<String>,
}

pub fn extract_global(args: Vec<String>) -> Result<(Vec<String>, GlobalFlags), String> {
    let mut rest = Vec::with_capacity(args.len());
    let mut flags = GlobalFlags::default();
    let mut iter = args.into_iter();
    let mut raw_only = false;

    while let Some(arg) = iter.next() {
        if raw_only {
            rest.push(arg);
            continue;
        }
        if arg == "--" {
            raw_only = true;
            rest.push(arg);
            continue;
        }
        if arg == "--config" || arg == "-c" {
            let val = iter
                .next()
                .ok_or_else(|| format!("{arg} 后面要跟配置文件路径"))?;
            flags.config = Some(val);
            continue;
        }
        if let Some(val) = arg.strip_prefix("--config=") {
            flags.config = Some(val.to_string());
            continue;
        }
        if arg == "--socket" {
            let val = iter
                .next()
                .ok_or_else(|| "--socket 后面要跟 socket 路径".to_string())?;
            flags.socket = Some(val);
            continue;
        }
        if let Some(val) = arg.strip_prefix("--socket=") {
            flags.socket = Some(val.to_string());
            continue;
        }
        rest.push(arg);
    }
    Ok((rest, flags))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_s(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    const FETCH_SPECS: &[FlagSpec] = &[
        FlagSpec::switch("force", Some('f')),
        FlagSpec::value("url", Some('u')),
        FlagSpec::value("mirror", Some('m')),
    ];

    #[test]
    fn 解析长短选项和位置参数() {
        let p = Parsed::parse(
            &vec_s(&["-f", "--mirror", "ghproxy", "pinyin", "--url=http://x"]),
            FETCH_SPECS,
            "fetch",
        )
        .unwrap();
        assert!(p.has("force"));
        assert_eq!(p.value("mirror"), Some("ghproxy"));
        assert_eq!(p.value("url"), Some("http://x"));
        assert_eq!(p.kind(), "pinyin");
        assert!(!p.help);
    }

    #[test]
    fn 未知选项报错并给拼写建议() {
        let err = Parsed::parse(&vec_s(&["--forse"]), FETCH_SPECS, "fetch").unwrap_err();
        assert!(err.contains("--force"), "{err}");
        assert!(err.contains("pliers fetch --help"), "{err}");
    }

    #[test]
    fn 识别子命令帮助和双横杠() {
        let p = Parsed::parse(&vec_s(&["pinyin", "--help"]), FETCH_SPECS, "fetch").unwrap();
        assert!(p.help);

        let p2 = Parsed::parse(&vec_s(&["--", "--not-a-flag"]), FETCH_SPECS, "fetch").unwrap();
        assert_eq!(p2.positional, vec!["--not-a-flag"]);
    }

    #[test]
    fn 提取全局选项不影响其余参数() {
        let (rest, global) =
            extract_global(vec_s(&["--config", "/tmp/a.toml", "status", "--json"])).unwrap();
        assert_eq!(global.config.as_deref(), Some("/tmp/a.toml"));
        assert_eq!(rest, vec!["status", "--json"]);
    }

    #[test]
    fn 开关不接受等号赋值() {
        let err = Parsed::parse(&vec_s(&["--force=true"]), FETCH_SPECS, "fetch").unwrap_err();
        assert!(err.contains("开关"), "{err}");
    }
}
