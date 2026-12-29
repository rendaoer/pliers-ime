//! 非终端管道模式下的行式配置交互（兼容自动化测试与脚本输入）。

use std::io::Write;

use super::manage::{apply_feedback, load_fields, target_label};
use super::{ACTIONS, Result, Target};
use crate::client::{self, Fields};
use crate::settings;
use crate::ui;

/// 非终端管道模式下的行式交互（兼容自动化测试与脚本输入）
pub(super) fn line_interactive(target: Target) -> Result<()> {
    let mut fields = load_fields(target)?;
    println!("改的是{}：", target_label(target));
    client::print_status(&fields);
    println!();
    print_items(&fields);

    let stdin = std::io::stdin();
    loop {
        print!("\n> ");
        std::io::stdout().flush()?;
        let Some(line) = read_line(&stdin)? else {
            println!();
            break;
        };
        let line = line.trim();
        match line {
            "" | "?" | "ls" | "list" | "help" => print_items(&fields),
            "q" | "quit" | "exit" => break,
            "s" | "status" => client::print_status(&fields),
            "r" | "reload" => {
                let fb = apply_feedback(target, "reload", "", &mut fields);
                println!("  {}", fb.message);
            }
            _ => {
                let number = line.parse::<usize>().ok();
                if let Some((cmd, ..)) = number
                    .filter(|index| *index > settings::SETTINGS.len())
                    .and_then(|index| ACTIONS.get(index - settings::SETTINGS.len() - 1))
                {
                    let fb = apply_feedback(target, cmd, "", &mut fields);
                    println!("  {}", fb.message);
                    continue;
                }
                let (key, value) = match number {
                    Some(index) if (1..=settings::SETTINGS.len()).contains(&index) => {
                        let spec = &settings::SETTINGS[index - 1];
                        print!(
                            "{}现在是 {}，改成？（回车不改，可选 {}）\n> ",
                            spec.label,
                            spec.display_value(fields.get(spec.status_field)),
                            spec.options_hint()
                        );
                        std::io::stdout().flush()?;
                        match read_line(&stdin)? {
                            Some(value) if !value.trim().is_empty() => {
                                (spec.key.to_string(), value.trim().to_string())
                            }
                            _ => continue,
                        }
                    }
                    Some(index) => {
                        println!("没有第 {index} 项（一共 {} 项）", settings::SETTINGS.len());
                        continue;
                    }
                    None if line.contains(' ') => match line.split_once(' ') {
                        Some((key, value)) => (key.to_string(), value.trim().to_string()),
                        None => continue,
                    },
                    None => {
                        println!(
                            "输编号（1-{}）或 `<项> <值>`，q 退出",
                            settings::SETTINGS.len()
                        );
                        continue;
                    }
                };
                let fb = apply_feedback(target, &key, &value, &mut fields);
                println!("  {}", fb.message);
            }
        }
    }
    Ok(())
}

fn print_items(fields: &Fields) {
    println!("能改的项（输编号，或者直接 `<项> <值>`；q 退出）：");
    for (index, spec) in settings::SETTINGS.iter().enumerate() {
        println!(
            "  {:>2}) {}  {:<26} 现在 {}  可选 {}",
            index + 1,
            ui::pad(spec.label, 12),
            spec.key,
            spec.display_value(fields.get(spec.status_field)),
            spec.options_hint()
        );
    }
    for (index, (key, label, _)) in ACTIONS.iter().enumerate() {
        println!(
            "  {:>2}) {label}   [{key}]",
            settings::SETTINGS.len() + index + 1
        );
    }
}

fn read_line(stdin: &std::io::Stdin) -> std::io::Result<Option<String>> {
    let mut line = String::new();
    if stdin.read_line(&mut line)? == 0 {
        Ok(None)
    } else {
        Ok(Some(line))
    }
}
