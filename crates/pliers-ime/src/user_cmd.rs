//! `pliers user`：用户个人学习数据（`user.db`）的查看、裁剪与隐私清理。
//!
//! * `pliers user` / `pliers user stats [--json]` —— 查看 `user.db` 路径、权限与各类条目统计
//! * `pliers user prune`                          —— 淘汰陈旧一次性记录并 `VACUUM` 擦除磁盘页
//! * `pliers user clear [all|bigrams|words|phrases|hidden] [--yes]` —— 清理指定范围并 `VACUUM`

use std::io::{self, IsTerminal, Write};

use pliers_engine::Config;
use pliers_engine::dict::{ClearScope, clear_user_data_at, prune_user_data_at, user_stats_at};

use crate::args::{FlagSpec, Parsed};
use crate::{client, help, ui, wizard};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn command(args: &[String]) -> Result<()> {
    let sub = args.first().map(String::as_str);
    match sub {
        Some("-h" | "--help" | "help") => {
            print!("{}", help::subcommand("user"));
            Ok(())
        }
        None if wizard::interactive() => interactive(),
        None => stats(&[]),
        Some("stats") => stats(&args[1..]),
        Some("prune") => prune(&args[1..]),
        Some("clear") => clear(&args[1..]),
        Some(flag) if flag.starts_with('-') => stats(args),
        Some(other) => Err(format!(
            "不认识的 `pliers user` 子命令 {other:?}（可用：stats / prune / clear，运行 `pliers user --help` 查看）"
        )
        .into()),
    }
}

fn stats(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[FlagSpec::switch("json", Some('j'))], "user stats")?;
    if parsed.help {
        print!("{}", help::subcommand("user"));
        return Ok(());
    }
    parsed.ensure_max_positional(0, "user stats")?;

    let config = Config::load()?;
    let path = config.user_path();
    let stats = user_stats_at(&path)?;
    let mode_str = file_mode_octal(&path);

    if parsed.has("json") {
        println!(
            "{}",
            ui::json_object(&[
                ("path", ui::json_str(&path.display().to_string())),
                ("exists", path.exists().to_string()),
                ("mode", ui::json_str(&mode_str)),
                ("learn", config.engine.learn.to_string()),
                ("file_bytes", stats.file_bytes.to_string()),
                ("words", stats.words.to_string()),
                ("phrases", stats.phrases.to_string()),
                ("bigrams", stats.bigrams.to_string()),
                ("hidden", stats.hidden.to_string()),
            ])
        );
        return Ok(());
    }

    println!("{}", ui::heading("用户学习数据（user.db）"));
    println!("  路径        {}", path.display());
    println!(
        "  文件        {}",
        if path.exists() {
            format!("{}（权限 {mode_str}）", ui::human_size(stats.file_bytes))
        } else {
            "尚未创建".into()
        }
    );
    println!(
        "  学习模式    {}",
        if config.engine.learn {
            "开启（正常学习；无痕/密码框自动暂停）"
        } else {
            "隐私模式（已暂停写入）"
        }
    );
    println!("  个人词频    {} 条（user_word）", stats.words);
    println!("  相邻搭配    {} 条（user_bigram）", stats.bigrams);
    println!("  自造词句    {} 条（user_phrase）", stats.phrases);
    println!("  屏蔽名单    {} 条（user_hidden）", stats.hidden);
    if !wizard::interactive() {
        println!();
        println!("{}", ui::heading("更多操作"));
        println!("  {}  淘汰陈旧一次性记录", ui::command("pliers user prune"));
        println!(
            "  {}  清空指定范围（all|bigrams|words|phrases|hidden）",
            ui::command("pliers user clear <范围>")
        );
        println!(
            "  {}  隐私模式（暂停学习）",
            ui::command("pliers config set engine.learn false")
        );
    }
    Ok(())
}

/// 终端直接运行 `pliers user`：先显示统计，再给出可选操作菜单
fn interactive() -> Result<()> {
    let mut focus = 0usize;
    loop {
        stats(&[])?;
        println!();
        let options = [
            ("裁剪陈旧记录", "淘汰 90 天以上一次性记录并按上限裁剪"),
            ("清空相邻搭配", "user_bigram：保留常用词频，只忘掉词语搭配"),
            ("清空个人词频", "user_word：候选排序恢复为词库默认"),
            ("清空自造词句", "user_phrase：删除自己输入被记住的词"),
            ("清空屏蔽名单", "user_hidden：恢复被屏蔽隐藏的候选"),
            ("全部清空", "删除全部学习记录并 VACUUM 擦除"),
            ("退出", ""),
        ];
        let Some(choice) =
            wizard::choose("选择操作（↑↓ 选择，Enter 执行，q 退出）", &options, focus)?
        else {
            return Ok(());
        };
        focus = choice;
        let scope = match choice {
            0 => {
                prune(&[])?;
                println!();
                continue;
            }
            1 => "bigrams",
            2 => "words",
            3 => "phrases",
            4 => "hidden",
            5 => "all",
            _ => return Ok(()),
        };
        let label = scope_label(parse_scope(scope)?);
        if wizard::confirm(&format!("确认清空「{label}」？此操作不可恢复"), false)? {
            clear(&[scope.to_string(), "--yes".to_string()])?;
        } else {
            println!("已取消。");
        }
        println!();
    }
}

fn prune(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[], "user prune")?;
    if parsed.help {
        print!("{}", help::subcommand("user"));
        return Ok(());
    }
    parsed.ensure_max_positional(0, "user prune")?;

    let config = Config::load()?;
    let path = config.user_path();
    if !path.exists() {
        println!("{} 尚无用户数据文件：{}", ui::dim("·"), path.display());
        return Ok(());
    }
    let removed = prune_user_data_at(&path)?;
    reload_running_if_any();
    println!(
        "{} 已淘汰 {removed} 条陈旧/超限记录，并完成 VACUUM 擦除与 0600 权限校验",
        ui::good("✓")
    );
    Ok(())
}

fn clear(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[FlagSpec::switch("yes", Some('y'))], "user clear")?;
    if parsed.help {
        print!("{}", help::subcommand("user"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "user clear")?;

    let scope_name = parsed.at(0).unwrap_or("all");
    let scope = parse_scope(scope_name)?;
    let config = Config::load()?;
    let path = config.user_path();
    if !path.exists() {
        println!("{} 尚无用户数据文件：{}", ui::dim("·"), path.display());
        return Ok(());
    }

    if !parsed.has("yes") {
        if !io::stdin().is_terminal() {
            return Err(format!(
                "非交互终端下清理用户数据需要显式加 `--yes`（例如：`pliers user clear {scope_name} --yes`）"
            )
            .into());
        }
        print!(
            "确认清理 {} 中的「{}」数据并擦除磁盘页？[y/N] ",
            path.display(),
            scope_label(scope)
        );
        io::stdout().flush()?;
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("已取消。");
            return Ok(());
        }
    }

    let removed = clear_user_data_at(&path, scope)?;
    reload_running_if_any();
    println!(
        "{} 已清理「{}」共 {removed} 条记录，并完成 VACUUM 擦除（权限 0600）",
        ui::good("✓"),
        scope_label(scope)
    );
    Ok(())
}

fn parse_scope(raw: &str) -> Result<ClearScope> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "all" => Ok(ClearScope::All),
        "bigrams" | "bigram" => Ok(ClearScope::Bigrams),
        "words" | "word" => Ok(ClearScope::Words),
        "phrases" | "phrase" => Ok(ClearScope::Phrases),
        "hidden" => Ok(ClearScope::Hidden),
        other => Err(format!(
            "不认识的清理范围 {other:?}（可用：all / bigrams / words / phrases / hidden）"
        )
        .into()),
    }
}

fn scope_label(scope: ClearScope) -> &'static str {
    match scope {
        ClearScope::All => "全部学习记录",
        ClearScope::Bigrams => "相邻词搭配（user_bigram）",
        ClearScope::Words => "个人词频（user_word）",
        ClearScope::Phrases => "自造词句（user_phrase）",
        ClearScope::Hidden => "屏蔽名单（user_hidden）",
    }
}

fn reload_running_if_any() {
    // 清理/裁剪完磁盘上的 user.db 后，若后台输入法正在运行，顺手让它重载内存 bigram 缓存
    let _ = client::ask("reload");
}

fn file_mode_octal(path: &std::path::Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| format!("{:04o}", m.permissions().mode() & 0o777))
            .unwrap_or_else(|_| "----".into())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        "n/a".into()
    }
}
