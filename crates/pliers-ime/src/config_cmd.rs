//! `pliers config` 与 `pliers set`：配置查询、修改、编辑与交互式设置面板。
//!
//! * `pliers config`         —— 交互式修改配置文件（非终端打印帮助）
//! * `pliers config get [k]` —— 读取配置项当前值（支持 `--json`）
//! * `pliers config list`    —— 列出全部 20 项配置与当前值（支持 `--json`）
//! * `pliers config set`     —— 写入配置文件并热重载（缺值弹选择器，`-t` 仅改内存）
//! * `pliers config show`    —— 打印 `config.toml` 原文
//! * `pliers config edit`    —— 用 `$VISUAL`/`$EDITOR` 编辑，保存退出后自动 `reload`
//! * `pliers config init`    —— 写入带注释的默认配置模板
//! * `pliers set`            —— 快捷修改运行中实例的内存配置（`-s`/`--save` 同步落盘）

use std::io::{IsTerminal, Write};

use pliers_engine::Config;

use crate::args::{FlagSpec, Parsed};
use crate::client::{self, Fields, Reply};
use crate::pick::{self, Picker, RawMode};
use crate::settings::{self, SettingSpec, ValueKind};
use crate::{help, ui, wizard};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// 交互模式改哪儿：跑着的实例，还是配置文件
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// `pliers set`：只改正在跑的实例
    Runtime,
    /// `pliers config set`：写进配置文件（实例会自动重读）
    File,
}

impl Target {
    fn label(self) -> &'static str {
        match self {
            Self::Runtime => "正在跑的实例（内存，重启后恢复）",
            Self::File => "配置文件（落盘，运行中的实例自动重读）",
        }
    }
}

/// 菜单里除了改配置，还有这两项快捷动作
const ACTIONS: &[(&str, &str)] = &[("reload", "重新读配置文件"), ("status", "看完整现状")];

/// `pliers config ...`
pub fn config_command(args: &[String]) -> Result<()> {
    let Some(sub) = args.first().map(String::as_str) else {
        if wizard::interactive() {
            return interactive(Target::File);
        }
        print!("{}", help::subcommand("config"));
        return Ok(());
    };
    if sub == "-h" || sub == "--help" {
        print!("{}", help::subcommand("config"));
        return Ok(());
    }
    let rest = &args[1..];
    match sub {
        "set" => config_set(rest),
        "get" => config_get(rest),
        "list" | "ls" => config_list(rest),
        "show" => config_show(rest),
        "edit" => config_edit(rest),
        "init" => config_init(rest),
        "path" => {
            // 顺手给出结果，同时轻声提示 `pliers path config`，比直接报错更贴心
            println!("{}", pliers_engine::config::config_path().display());
            Ok(())
        }
        other => {
            let guess = ui::suggest(other, &["set", "get", "list", "show", "edit", "init"], 2)
                .map(|s| format!("，你是不是想输 `pliers config {s}`"))
                .unwrap_or_default();
            Err(format!(
                "不认识的 config 子命令 {other:?}{guess}（可用：set / get / list / show / edit / init）"
            )
            .into())
        }
    }
}

/// `pliers set [项] [值] [--save]`
pub fn set_command(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("save", Some('s'))];
    let parsed = Parsed::parse(args, SPECS, "set")?;
    if parsed.help {
        print!("{}", help::subcommand("set"));
        return Ok(());
    }
    parsed.ensure_max_positional(2, "set")?;

    let target = if parsed.has("save") {
        Target::File
    } else {
        Target::Runtime
    };

    match (parsed.at(0), parsed.at(1)) {
        (None, _) => interactive(target),
        (Some(key), None) => set_single_interactive(target, key),
        (Some(key), Some(value)) => match target {
            Target::File => write_config_setting(key, value),
            Target::Runtime => {
                let request = format!("set {key} {value}");
                let hint = format!("想改配置文件（不需要实例在跑）：pliers config {request}");
                client::remote(&request, &hint)
            }
        },
    }
}

/// `pliers config set [项] [值] [--temp]`
fn config_set(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("temp", Some('t'))];
    let parsed = Parsed::parse(args, SPECS, "config set")?;
    if parsed.help {
        print!("{}", help::subcommand("config"));
        return Ok(());
    }
    parsed.ensure_max_positional(2, "config set")?;

    let target = if parsed.has("temp") {
        Target::Runtime
    } else {
        Target::File
    };

    match (parsed.at(0), parsed.at(1)) {
        (None, _) => interactive(target),
        (Some(key), None) => set_single_interactive(target, key),
        (Some(key), Some(value)) => match target {
            Target::File => write_config_setting(key, value),
            Target::Runtime => {
                let request = format!("set {key} {value}");
                let hint = "没在跑时不能使用 `--temp`，请去掉 `--temp` 直接写配置文件";
                client::remote(&request, hint)
            }
        },
    }
}

/// `pliers config get [项] [--json]`
fn config_get(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("json", Some('j'))];
    let parsed = Parsed::parse(args, SPECS, "config get")?;
    if parsed.help {
        print!("{}", help::subcommand("config"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "config get")?;
    let Some(key) = parsed.at(0) else {
        return config_list(args);
    };
    let Some(spec) = settings::find(key) else {
        return Err(settings::with_key_hint(format!("不认识的配置项 {key:?}"), key).into());
    };
    let config = read_config()?;
    let value = spec.value_from_config(&config);
    if parsed.has("json") {
        println!(
            "{}",
            ui::json_object(&[
                ("key", ui::json_str(spec.key)),
                ("value", ui::json_str(&value)),
            ])
        );
    } else {
        println!("{value}");
    }
    Ok(())
}

/// `pliers config list [--json]`
fn config_list(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("json", Some('j'))];
    let parsed = Parsed::parse(args, SPECS, "config list")?;
    if parsed.help {
        print!("{}", help::subcommand("config"));
        return Ok(());
    }
    parsed.ensure_max_positional(0, "config list")?;
    let config = read_config()?;

    if parsed.has("json") {
        let items: Vec<String> = settings::SETTINGS
            .iter()
            .map(|spec| {
                let value = spec.value_from_config(&config);
                let choices = match spec.kind {
                    ValueKind::Choice(opts) => {
                        let arr: Vec<String> = opts.iter().map(|s| ui::json_str(s)).collect();
                        ui::json_array(&arr)
                    }
                    ValueKind::Text => "null".to_string(),
                };
                ui::json_object(&[
                    ("key", ui::json_str(spec.key)),
                    ("label", ui::json_str(spec.label)),
                    ("group", ui::json_str(spec.group)),
                    ("value", ui::json_str(&value)),
                    ("choices", choices),
                    ("description", ui::json_str(spec.desc)),
                ])
            })
            .collect();
        println!("{}", ui::json_array(&items));
        return Ok(());
    }

    const GROUPS: &[&str] = &["方案", "词库", "习惯", "英文", "外观"];
    for (idx, group) in GROUPS.iter().enumerate() {
        if idx > 0 {
            println!();
        }
        println!("{}", ui::heading(group));
        for spec in settings::SETTINGS.iter().filter(|s| s.group == *group) {
            let raw = spec.value_from_config(&config);
            let value_col = if raw.is_empty() {
                ui::dim(pick::pad("—", 18))
            } else {
                pick::pad(&raw, 18)
            };
            println!(
                "  {}  {}  {}",
                ui::command(pick::pad(spec.key, 28)),
                value_col,
                ui::dim(spec.desc)
            );
        }
    }
    Ok(())
}

/// `pliers config show`
fn config_show(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[], "config show")?;
    if parsed.help {
        print!("{}", help::subcommand("config"));
        return Ok(());
    }
    parsed.ensure_max_positional(0, "config show")?;
    let path = pliers_engine::config::config_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            print!("{text}");
            if !text.ends_with('\n') {
                println!();
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!(
                "{} 尚不存在（当前全部使用内置默认值）。\n生成一份带注释的模板：{}",
                path.display(),
                ui::command("pliers config init")
            );
            Ok(())
        }
        Err(e) => Err(format!("读不了 {}：{e}", path.display()).into()),
    }
}

/// `pliers config edit`
fn config_edit(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[], "config edit")?;
    if parsed.help {
        print!("{}", help::subcommand("config"));
        return Ok(());
    }
    parsed.ensure_max_positional(0, "config edit")?;
    let path = pliers_engine::config::config_path();
    if pliers_engine::config::config_is_read_only(&path) {
        return Err(format!(
            "{} 是只读文件（可能是 Nix/Hjem 声明式生成的符号链接），无法直接编辑。\n\
             临时调试请用：`pliers set <项> <值>`",
            path.display()
        )
        .into());
    }
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, pliers_engine::EXAMPLE_CONFIG)?;
        println!("{} 还不存在，先写了一份带注释的模板", path.display());
    }
    let editor = pick_editor();
    let status = std::process::Command::new(&editor).arg(&path).status()?;
    if !status.success() {
        return Err(format!("{editor} 退出了（{status}）").into());
    }
    match client::ask("reload") {
        Ok(Reply::Done(payload)) => {
            let fields = Fields::parse(&payload);
            println!(
                "{} 正在跑的实例已重读：{}",
                ui::good("✓"),
                client::status_summary(&fields)
            );
        }
        Ok(Reply::Failed(msg)) => {
            println!("{} 配置文件已保存，但实例重读失败：{msg}", ui::warn("!"));
        }
        Err(_) => {
            println!("已保存（没有运行中的实例，下次启动生效）");
        }
    }
    Ok(())
}

/// 优先 `$VISUAL` → `$EDITOR` → `hx` → `vi`
pub fn pick_editor() -> String {
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            return val;
        }
    }
    if std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|dir| dir.join("hx").is_file()))
    {
        return "hx".to_string();
    }
    "vi".to_string()
}

/// `pliers config init [--force]`
pub fn config_init(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("force", Some('f'))];
    let parsed = Parsed::parse(args, SPECS, "config init")?;
    if parsed.help {
        print!("{}", help::subcommand("config"));
        return Ok(());
    }
    parsed.ensure_max_positional(0, "config init")?;
    write_template(parsed.has("force"))
}

/// 写一份带注释的配置模板（`pliers config init` / `pliers init` / `pliers --init-config` 共用）
pub fn write_template(force: bool) -> Result<()> {
    let path = pliers_engine::config::config_path();
    if path.exists() && !force {
        println!("{} 已经在了（要覆盖就加 --force）", path.display());
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, pliers_engine::EXAMPLE_CONFIG)?;
    println!("写到 {}", path.display());
    println!("编辑它，然后 `pliers reload` 让它生效（不用重启）");
    Ok(())
}

/// 写入一项配置到 `config.toml`，并通知运行中的实例重读（只读配置下回退改内存）
fn write_config_setting(key: &str, value: &str) -> Result<()> {
    let path = pliers_engine::config::config_path();
    if pliers_engine::config::config_is_read_only(&path) {
        return match client::ask(&format!("set {key} {value}")) {
            Ok(Reply::Done(payload)) => {
                let fresh = Fields::parse(&payload);
                println!(
                    "{} {} 是只读文件，未落盘（重启后恢复）",
                    ui::warn("!"),
                    path.display()
                );
                let changed = fresh.get("changed");
                if !changed.is_empty() {
                    println!("{} 已改内存：{changed}", ui::good("✓"));
                } else {
                    println!("{} 已改内存：{key} = {value}", ui::good("✓"));
                }
                Ok(())
            }
            Ok(Reply::Failed(msg)) => Err(format!("没改成：{msg}").into()),
            Err(_) => Err(format!(
                "{} 是只读文件（可能是 Nix/Hjem 管理的符号链接），无法落盘，且没有运行中的实例可改内存。",
                path.display()
            )
            .into()),
        };
    }
    pliers_engine::config::write_setting(&path, key, value)
        .map_err(|e| settings::with_key_hint(e, key))?;
    println!("{} 写到 {}", ui::good("✓"), path.display());
    println!("  {key} = {value}");
    match client::ask("reload") {
        Ok(Reply::Done(payload)) => {
            let fields = Fields::parse(&payload);
            println!("正在跑的实例已经重读：{}", client::status_summary(&fields));
        }
        Ok(Reply::Failed(message)) => println!("（文件写了，但实例说：{message}）"),
        Err(_) => println!("（现在没有实例在跑，下次启动就用它）"),
    }
    Ok(())
}

/// 只给了 `<项>`、没给 `<值>` 时：终端下直接弹出该项的选择器或输入框！
fn set_single_interactive(target: Target, key: &str) -> Result<()> {
    let Some(spec) = settings::find(key) else {
        return Err(settings::with_key_hint(format!("不认识的配置项 {key:?}"), key).into());
    };
    if !wizard::interactive() {
        return Err(format!(
            "缺少配置值：用法 `pliers {} {key} <值>`（可选：{}）",
            if target == Target::File {
                "config set"
            } else {
                "set"
            },
            spec.options_hint()
        )
        .into());
    }

    let fields = load_fields(target)?;
    let current = fields.get(spec.status_field).to_string();
    let Some(value) = prompt_value(spec, &current)? else {
        println!("已取消");
        return Ok(());
    };
    if value == current {
        println!("没改：还是 {current}");
        return Ok(());
    }
    match target {
        Target::File => write_config_setting(key, &value),
        Target::Runtime => {
            let req = format!("set {key} {value}");
            client::remote(&req, "连不上运行中的实例")
        }
    }
}

/// 弹出单项值的选择器或行输入框
fn prompt_value(spec: &SettingSpec, current: &str) -> Result<Option<String>> {
    let _raw = RawMode::enable()?;
    prompt_value_in_raw(spec, current)
}

fn prompt_value_in_raw(spec: &SettingSpec, current: &str) -> Result<Option<String>> {
    let shown = spec.display_value(current);
    match spec.kind {
        ValueKind::Choice(allowed) => {
            let items = allowed
                .iter()
                .map(|value| pick::Item::new(*value).marked(*value == current))
                .collect();
            let mut values = Picker::new(
                format!("{}（{}）改成？（现在 {shown}）", spec.label, spec.key),
                items,
            );
            if let Some(index) = allowed.iter().position(|value| *value == current) {
                values.focus(index);
            }
            Ok(values.run()?.map(|index| allowed[index].to_string()))
        }
        ValueKind::Text => Ok(pick::input_line(
            &format!("{}（{}）改成？（现在 {shown}）", spec.label, spec.key),
            current,
        )?),
    }
}

/// 主菜单都有哪些项（带搜索隐藏关键字 `spec.key`，支持 `/` 搜英文配置名）
pub fn menu_entries(fields: &Fields) -> Vec<pick::Item> {
    let mut items: Vec<pick::Item> = settings::SETTINGS
        .iter()
        .map(|spec| {
            pick::Item::new(spec.label)
                .detail(
                    spec.display_value(fields.get(spec.status_field)),
                    spec.options_hint(),
                )
                .search_hint(spec.key)
        })
        .collect();
    items.extend(
        ACTIONS
            .iter()
            .map(|(cmd, label)| pick::Item::new(*label).search_hint(*cmd)),
    );
    items
}

fn load_fields(target: Target) -> Result<Fields> {
    match target {
        Target::File => {
            let path = pliers_engine::config::config_path();
            if pliers_engine::config::config_is_read_only(&path)
                && let Ok(Reply::Done(payload)) = client::ask("status")
            {
                return Ok(Fields::parse(&payload));
            }
            Ok(client::fields_from_config(&read_config()?))
        }
        Target::Runtime => match client::ask("status") {
            Ok(Reply::Done(payload)) => Ok(Fields::parse(&payload)),
            Ok(Reply::Failed(message)) => Err(format!("没拿到现状：{message}").into()),
            Err(error) => Err(client::offline_hint(
                &error,
                "`pliers set` 改的是正在跑的实例；改配置文件用 `pliers config set`",
            )
            .into()),
        },
    }
}

/// 交互式配置入口：真终端走可滚动可搜索的 `fancy`，非终端退回行式（脚本/自动化测试用）
pub fn interactive(target: Target) -> Result<()> {
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        return fancy(target);
    }
    line_interactive(target)
}

/// 主菜单每轮结束后、下一轮重画前要做的事（先清屏画标题，再在标题下显示结果）
enum Deferred {
    None,
    Apply(&'static str, String),
    Reload,
    Status,
    Note(String),
}

fn target_label(target: Target) -> &'static str {
    if target == Target::File
        && pliers_engine::config::config_is_read_only(&pliers_engine::config::config_path())
    {
        "只读配置 → 正在跑的实例（内存，重启后恢复）"
    } else {
        target.label()
    }
}

fn fancy_header(target: Target, fields: &Fields) {
    let mut buf = String::new();
    // 原地回到左上角并用同步帧输出，逐行擦除行尾，避免清屏闪烁
    buf.push_str("\x1b[?2026h\x1b[H");
    buf.push_str(&format!(
        "{}  {}\x1b[K\r\n",
        ui::heading("交互式设置"),
        ui::dim(target_label(target))
    ));
    buf.push_str(&format!(
        "  {}\x1b[K\r\n",
        ui::dim(client::status_summary(fields))
    ));
    buf.push_str("\x1b[2K\r\n");
    let mut out = std::io::stdout();
    let _ = out.write_all(buf.as_bytes());
}

fn fancy(target: Target) -> Result<()> {
    let _raw = RawMode::enable()?;
    let mut fields = load_fields(target)?;
    let mut last = 0usize;
    let mut deferred = Deferred::None;
    // 仅在首次进入交互页时清一次屏，后续轮次原地覆盖重绘
    print!("\x1b[2J\x1b[H");
    let _ = std::io::stdout().flush();
    loop {
        fancy_header(target, &fields);
        match std::mem::replace(&mut deferred, Deferred::None) {
            Deferred::None => {}
            Deferred::Apply(key, value) => {
                print!("\x1b[2K");
                apply(target, key, &value, &mut fields, true)?;
                print!("\x1b[K\x1b[2K\r\n");
            }
            Deferred::Reload => {
                print!("\x1b[2K");
                apply(target, "reload", "", &mut fields, true)?;
                print!("\x1b[K\x1b[2K\r\n");
            }
            Deferred::Status => {
                print!("\x1b[J");
                client::print_status(&fields);
                print!("\x1b[2K\r\n");
            }
            Deferred::Note(text) => print!("\x1b[2K  {text}\r\n\x1b[2K\r\n"),
        }

        let mut menu = Picker::new("要改哪一项？", menu_entries(&fields))
            .searchable(true)
            .with_hotkey(' ', "快速切换")
            .keep_on_exit(true);
        menu.focus(last);
        let (choice, quick) = match menu.run_ex()? {
            pick::PickEvent::Chosen(i) => (i, false),
            pick::PickEvent::Hotkey(i) => (i, true),
            pick::PickEvent::Cancel => break,
        };
        last = choice;

        if let Some(spec) = settings::SETTINGS.get(choice) {
            let current = fields.get(spec.status_field).to_string();
            if quick {
                // 空格：枚举项直接切到下一个值（开/关即互相切换）；文本项请用 Enter 编辑
                deferred = match spec.kind {
                    ValueKind::Choice(allowed) if !allowed.is_empty() => {
                        let next = allowed
                            .iter()
                            .position(|v| *v == current)
                            .map_or(0, |i| (i + 1) % allowed.len());
                        Deferred::Apply(spec.key, allowed[next].to_string())
                    }
                    _ => Deferred::Note(format!(
                        "{} 是自由文本项，请按 Enter 编辑",
                        ui::dim(spec.label)
                    )),
                };
                continue;
            }
            // 进入子页面：保留标题，清掉旧菜单再弹出取值选择
            fancy_header(target, &fields);
            print!("\x1b[J  {} {}\r\n\r\n\x1b[?2026l", ui::dim("›"), ui::bold(spec.label));
            let _ = std::io::stdout().flush();
            let Some(value) = prompt_value_in_raw(spec, &current)? else {
                continue;
            };
            deferred = if value == current {
                Deferred::Note(format!(
                    "{} 没改：{} 仍是 {current}",
                    ui::dim("·"),
                    spec.key
                ))
            } else {
                Deferred::Apply(spec.key, value)
            };
            continue;
        }

        deferred = match ACTIONS.get(choice - settings::SETTINGS.len()) {
            Some(("reload", _)) => Deferred::Reload,
            Some(("status", _)) => Deferred::Status,
            _ => Deferred::None,
        };
    }
    print!("\x1b[?2026l\x1b[?25h");
    println!("好，就这样。");
    Ok(())
}

fn line_interactive(target: Target) -> Result<()> {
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
            "r" | "reload" => apply(target, "reload", "", &mut fields, false)?,
            _ => {
                let number = line.parse::<usize>().ok();
                if let Some(action) = number
                    .filter(|index| *index > settings::SETTINGS.len())
                    .and_then(|index| ACTIONS.get(index - settings::SETTINGS.len() - 1))
                {
                    apply(target, action.0, "", &mut fields, false)?;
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
                apply(target, &key, &value, &mut fields, false)?;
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
            pick::pad(spec.label, 12),
            spec.key,
            spec.display_value(fields.get(spec.status_field)),
            spec.options_hint()
        );
    }
    for (index, (key, label)) in ACTIONS.iter().enumerate() {
        println!(
            "  {:>2}) {label}   [{key}]",
            settings::SETTINGS.len() + index + 1
        );
    }
}

/// 交互模式里应用修改。`compact = true` 时（fancy 模式）只打印一行紧凑反馈，避免 11 行刷屏
fn apply(target: Target, key: &str, value: &str, fields: &mut Fields, compact: bool) -> Result<()> {
    match target {
        Target::Runtime => {
            if key == "reload" {
                match client::ask("reload")? {
                    Reply::Done(payload) => {
                        *fields = Fields::parse(&payload);
                        if compact {
                            println!(
                                "  {} 已重载：{}",
                                ui::good("✓"),
                                client::status_summary(fields)
                            );
                        } else {
                            println!();
                            client::print_status(fields);
                        }
                    }
                    Reply::Failed(message) => println!("  {} 没成功：{message}", ui::bad("✗")),
                }
                return Ok(());
            }
            match client::ask(&format!("set {key} {value}"))? {
                Reply::Done(payload) => {
                    let fresh = Fields::parse(&payload);
                    if !fresh.get("changed").is_empty() {
                        println!("  {} 改好了：{}", ui::good("✓"), fresh.get("changed"));
                    }
                    *fields = fresh;
                    if !compact {
                        println!();
                        client::print_status(fields);
                    }
                }
                Reply::Failed(message) => println!("  {} 没改成：{message}", ui::bad("✗")),
            }
        }
        Target::File if key == "reload" => {
            let _ = client::ask("reload");
            *fields = load_fields(Target::File)?;
            println!("  {} 重新读了配置文件", ui::good("✓"));
            if !compact {
                println!();
                client::print_status(fields);
            }
        }
        Target::File => {
            let path = pliers_engine::config::config_path();
            if pliers_engine::config::config_is_read_only(&path) {
                match client::ask(&format!("set {key} {value}")) {
                    Ok(Reply::Done(payload)) => {
                        let fresh = Fields::parse(&payload);
                        let changed = fresh.get("changed");
                        if !changed.is_empty() {
                            println!(
                                "  {} 已改内存（只读配置未落盘）：{changed}",
                                ui::good("✓")
                            );
                        } else {
                            println!(
                                "  {} 已改内存（只读配置未落盘）：{key} = {value}",
                                ui::good("✓")
                            );
                        }
                        *fields = fresh;
                        if !compact {
                            println!();
                            client::print_status(fields);
                        }
                    }
                    Ok(Reply::Failed(message)) => {
                        println!("  {} 没改成：{message}", ui::bad("✗"));
                    }
                    Err(_) => {
                        println!(
                            "  {} {} 是只读文件，无法落盘，且没有运行中的实例可改内存",
                            ui::bad("✗"),
                            path.display()
                        );
                    }
                }
                return Ok(());
            }
            match pliers_engine::config::write_setting(&path, key, value) {
                Ok(()) => {
                    let reloaded = matches!(client::ask("reload"), Ok(Reply::Done(_)));
                    *fields = client::fields_from_config(&read_config()?);
                    let suffix = if reloaded { "（已热重载）" } else { "" };
                    println!(
                        "  {} 写进 {}：{key} = {value}{suffix}",
                        ui::good("✓"),
                        path.display()
                    );
                    if !compact {
                        println!();
                        client::print_status(fields);
                    }
                }
                Err(e) => println!("  {} 没写成：{e}", ui::bad("✗")),
            }
        }
    }
    Ok(())
}

/// 读并解析配置文件（不存在就当默认值）
pub fn read_config() -> Result<Config> {
    let path = pliers_engine::config::config_path();
    if !path.exists() {
        return Ok(Config::default());
    }
    let text = std::fs::read_to_string(&path)?;
    Config::parse(&text)
}

fn read_line(stdin: &std::io::Stdin) -> std::io::Result<Option<String>> {
    let mut line = String::new();
    if stdin.read_line(&mut line)? == 0 {
        Ok(None)
    } else {
        Ok(Some(line))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAYLOAD: &str = concat!(
        "kind=double-pinyin\tlayout=flypy\tname=\tsentence=true\t",
        "dict=/home/dao/.local/share/pliers/pinyin.db（131 MB）\t",
        "dict_path=/home/dao/.local/share/pliers/pinyin.db\t",
        "candidates=9\tpool=90\ttoggle=ctrl+space\tstart=chinese\tindicator=true\t",
        "chinese_punctuation=true\tenglish=true\tenglish_limit=5\tenglish_path=\t",
        "mode=中\tconfig=/home/dao/.config/pliers/config.toml",
    );

    #[test]
    fn 菜单列出所有项和现状() {
        let fields = Fields::parse(PAYLOAD);
        let items = menu_entries(&fields);
        assert_eq!(items.len(), settings::SETTINGS.len() + ACTIONS.len());
        assert_eq!(items[0].label, "输入方案");
        assert_eq!(items[0].now, "double-pinyin");
        assert_eq!(items[0].search_hint, "scheme.kind");
        assert_eq!(items[settings::SETTINGS.len()].label, "重新读配置文件");
    }

    #[test]
    fn 开关类显示成开和关() {
        let fields = Fields::parse(PAYLOAD);
        let sentence = menu_entries(&fields)
            .into_iter()
            .find(|item| item.label == "整句候选")
            .expect("菜单里该有整句候选");
        assert_eq!(sentence.now, "开");
        assert_eq!(sentence.options, "true / false");
    }
}
