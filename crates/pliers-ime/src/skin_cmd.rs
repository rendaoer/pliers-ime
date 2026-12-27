//! `pliers skin`：候选框皮肤管理（列出 / 切换 / 创建 / 编辑 / 查看详情）。

use std::io::Write;

use pliers_engine::skin::{self, PopupLayout, SkinColors};

use crate::args::{FlagSpec, Parsed};
use crate::client::{self, Fields, Reply};
use crate::{config_cmd, help, pick, ui, wizard};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn command(args: &[String]) -> Result<()> {
    let Some(sub) = args.first().map(String::as_str) else {
        if wizard::interactive() {
            return interactive_pick();
        }
        return list_cmd(&[]);
    };
    if sub == "-h" || sub == "--help" {
        print!("{}", help::subcommand("skin"));
        return Ok(());
    }
    let rest = &args[1..];
    match sub {
        "list" | "ls" => list_cmd(rest),
        "use" | "set" => use_cmd(rest),
        "create" | "new" => create_cmd(rest),
        "edit" => edit_cmd(rest),
        "show" => show_cmd(rest),
        "dir" | "path" => {
            println!("{}", skin::skins_dir().display());
            Ok(())
        }
        other => {
            let guess = ui::suggest(other, &["list", "use", "create", "edit", "show", "dir"], 2)
                .map(|s| format!("，你是不是想输 `pliers skin {s}`"))
                .unwrap_or_default();
            Err(format!(
                "不认识的 skin 子命令 {other:?}{guess}（可用：list / use / create / edit / show / dir）"
            )
            .into())
        }
    }
}

fn current_skin_name(config: &pliers_engine::Config) -> String {
    let path = pliers_engine::config::config_path();
    if pliers_engine::config::config_is_read_only(&path)
        && let Ok(Reply::Done(payload)) = client::ask("status")
    {
        let fields = Fields::parse(&payload);
        let live = fields.get("popup_theme").trim();
        if !live.is_empty() {
            return live.to_string();
        }
    }
    config.popup.theme.trim().to_string()
}

fn target_hint() -> &'static str {
    if pliers_engine::config::config_is_read_only(&pliers_engine::config::config_path()) {
        "只读配置 → 正在跑的实例（内存，重启后恢复）"
    } else {
        "配置文件（落盘，运行中的实例自动重读）"
    }
}

fn interactive_pick() -> Result<()> {
    let _raw = pick::RawMode::enable()?;
    let mut focus = 0usize;
    let mut first_render = true;
    let mut feedback: Option<String> = None;

    print!("\x1b[2J\x1b[H");
    let _ = std::io::stdout().flush();

    loop {
        let config = config_cmd::read_config().unwrap_or_default();
        let current = current_skin_name(&config);
        let entries = skin::list_skins();
        let items: Vec<pick::Item> = entries
            .iter()
            .map(|entry| {
                let tag = if entry.builtin { "内置" } else { "自定义" };
                pick::Item::new(&entry.name)
                    .detail(
                        format!("{tag} · {}", entry.layout.as_str()),
                        &entry.description,
                    )
                    .marked(entry.name == current)
            })
            .collect();
        if first_render {
            if let Some(pos) = entries.iter().position(|e| e.name == current) {
                focus = pos;
            }
            first_render = false;
        }

        let mut header = String::from("\x1b[?2026h\x1b[H");
        header.push_str(&format!(
            "{}  {}\x1b[K\r\n",
            ui::heading("候选框皮肤管理"),
            ui::dim(target_hint())
        ));
        header.push_str(&format!(
            "  {} {}\x1b[K\r\n",
            ui::dim("当前生效："),
            ui::bold(&current)
        ));
        if let Some(note) = &feedback {
            header.push_str(&format!("  {note}\x1b[K\r\n"));
        }
        header.push_str("\x1b[2K\r\n");
        let mut out = std::io::stdout();
        let _ = out.write_all(header.as_bytes());

        let mut picker = pick::Picker::new("选择候选框皮肤", items)
            .searchable(true)
            .with_hotkey(' ', "立即切换")
            .keep_on_exit(true);
        picker.focus(focus.min(entries.len().saturating_sub(1)));
        let idx = match picker.run_ex()? {
            pick::PickEvent::Chosen(i) | pick::PickEvent::Hotkey(i) => i,
            pick::PickEvent::Cancel => break,
        };
        focus = idx;
        feedback = Some(match apply_skin_message(&entries[idx].name, false) {
            Ok(msg) => msg,
            Err(e) => format!("{} {e}", ui::bad("✗")),
        });
    }
    print!("\x1b[?2026l\x1b[?25h");
    println!("好，就这样。");
    Ok(())
}

fn list_cmd(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("json", Some('j'))];
    let parsed = Parsed::parse(args, SPECS, "skin list")?;
    if parsed.help {
        print!("{}", help::subcommand("skin"));
        return Ok(());
    }
    parsed.ensure_max_positional(0, "skin list")?;

    let config = config_cmd::read_config().unwrap_or_default();
    let current = current_skin_name(&config);
    let entries = skin::list_skins();

    if parsed.has("json") {
        let arr: Vec<String> = entries
            .iter()
            .map(|e| {
                ui::json_object(&[
                    ("name", ui::json_str(&e.name)),
                    ("active", (e.name == current).to_string()),
                    ("builtin", e.builtin.to_string()),
                    ("layout", ui::json_str(e.layout.as_str())),
                    ("description", ui::json_str(&e.description)),
                    (
                        "path",
                        e.path.as_ref().map_or("null".to_string(), |p| {
                            ui::json_str(&p.display().to_string())
                        }),
                    ),
                ])
            })
            .collect();
        println!("{}", ui::json_array(&arr));
        return Ok(());
    }

    println!("{}", ui::heading("可用皮肤"));
    for entry in &entries {
        let active = if entry.name == current {
            ui::good("●")
        } else {
            " ".to_string()
        };
        let badge = if entry.builtin {
            ui::dim(pick::pad("内置", 6))
        } else {
            ui::command(pick::pad("自定义", 6))
        };
        println!(
            "  {active} {}  {badge}  {}  {}",
            ui::bold(pick::pad(&entry.name, 20)),
            ui::dim(pick::pad(entry.layout.as_str(), 10)),
            ui::dim(&entry.description),
        );
    }
    println!();
    println!(
        "  {}",
        ui::dim(format!(
            "自定义皮肤目录：{}（新建：`pliers skin create <名字>`）",
            skin::skins_dir().display()
        ))
    );
    Ok(())
}

fn use_cmd(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("temp", Some('t'))];
    let parsed = Parsed::parse(args, SPECS, "skin use")?;
    if parsed.help {
        print!("{}", help::subcommand("skin"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "skin use")?;
    let Some(name) = parsed.at(0) else {
        if wizard::interactive() {
            return interactive_pick();
        }
        return Err("用法：pliers skin use <皮肤名> [--temp]".into());
    };
    apply_skin(name, parsed.has("temp"))
}

fn apply_skin(name: &str, temp: bool) -> Result<()> {
    let msg = apply_skin_message(name, temp)?;
    println!("{msg}");
    Ok(())
}

fn apply_skin_message(name: &str, temp: bool) -> Result<String> {
    if !skin::skin_exists(name) {
        let names: Vec<String> = skin::list_skins().into_iter().map(|e| e.name).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let guess = ui::suggest(name, &refs, 2)
            .map(|s| format!("，你是不是想输 `{s}`"))
            .unwrap_or_default();
        return Err(format!(
            "找不到皮肤 {name:?}{guess}（运行 `pliers skin list` 查看可用皮肤，或 `pliers skin create {name}` 新建）"
        )
        .into());
    }
    let path = pliers_engine::config::config_path();
    let read_only = pliers_engine::config::config_is_read_only(&path);
    if temp || read_only {
        let req = format!("set popup.theme {name}");
        return match client::ask(&req) {
            Ok(Reply::Done(_)) => Ok(if read_only && !temp {
                format!(
                    "{} 已切换运行中实例皮肤为 {}（只读配置未落盘）",
                    ui::good("✓"),
                    ui::bold(name)
                )
            } else {
                format!(
                    "{} 已临时切换候选框皮肤为 {}",
                    ui::good("✓"),
                    ui::bold(name)
                )
            }),
            Ok(Reply::Failed(msg)) => Err(msg.into()),
            Err(_) => Err(if read_only && !temp {
                format!(
                    "{} 是只读文件，无法落盘，且没有运行中的实例可改内存",
                    path.display()
                )
            } else {
                "没在跑时不能使用 `--temp`，请去掉 `--temp` 直接写配置文件".to_string()
            }
            .into()),
        };
    }
    pliers_engine::config::write_setting(&path, "popup.theme", name)?;
    let suffix = match client::ask("reload") {
        Ok(Reply::Done(_)) => "（已热更新候选框）".to_string(),
        Ok(Reply::Failed(msg)) => format!("（文件已写入，但实例重载报错：{msg}）"),
        Err(_) => "（当前没有运行中的实例，下次启动生效）".to_string(),
    };
    Ok(format!(
        "{} 已切换皮肤为 {}{suffix}",
        ui::good("✓"),
        ui::bold(name)
    ))
}

fn create_cmd(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[
        FlagSpec::value("from", None),
        FlagSpec::value("layout", Some('l')),
        FlagSpec::switch("force", Some('f')),
    ];
    let parsed = Parsed::parse(args, SPECS, "skin create")?;
    if parsed.help {
        print!("{}", help::subcommand("skin"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "skin create")?;
    let Some(name) = parsed.at(0) else {
        return Err("用法：pliers skin create <名字> [--from light|dark|nord|...] [--layout horizontal|vertical]".into());
    };
    let base = parsed.value("from").unwrap_or("light");
    if SkinColors::builtin(base).is_none() {
        return Err(format!(
            "--from 的基准主题 {base:?} 不存在（可选：{}）",
            skin::BUILTIN_THEMES.join(" / ")
        )
        .into());
    }
    let layout = match parsed.value("layout") {
        Some(raw) => PopupLayout::parse(raw)?,
        None => PopupLayout::Horizontal,
    };
    let path = skin::skin_file_path(name);
    if path.exists() && !parsed.has("force") {
        return Err(format!("{} 已经存在（要覆盖请加 --force）", path.display()).into());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let content = skin::skin_template(name, base, layout);
    std::fs::write(&path, content)?;
    println!("{} 已生成自定义皮肤：{}", ui::good("✓"), path.display());
    println!(
        "  编辑配色/布局：{}    立即启用：{}",
        ui::command(format!("pliers skin edit {name}")),
        ui::command(format!("pliers skin use {name}")),
    );
    Ok(())
}

fn edit_cmd(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[], "skin edit")?;
    if parsed.help {
        print!("{}", help::subcommand("skin"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "skin edit")?;
    let name = match parsed.at(0) {
        Some(name) => name.to_string(),
        None => config_cmd::read_config()?.popup.theme,
    };
    let path = skin::skin_file_path(&name);
    if !path.is_file() {
        return Err(format!(
            "自定义皮肤文件不存在：{}\n若要基于内置主题定制，请先运行：`pliers skin create {name}`",
            path.display()
        )
        .into());
    }
    let editor = config_cmd::pick_editor();
    let status = std::process::Command::new(&editor).arg(&path).status()?;
    if !status.success() {
        return Err(format!("{editor} 退出了（{status}）").into());
    }
    match client::ask("reload") {
        Ok(Reply::Done(payload)) => {
            let fields = Fields::parse(&payload);
            println!(
                "{} 已保存并通知实例热更新（当前皮肤：{}）",
                ui::good("✓"),
                fields.get("popup_theme")
            );
        }
        Ok(Reply::Failed(msg)) => println!("{} 已保存，但实例重载失败：{msg}", ui::warn("!")),
        Err(_) => println!("已保存"),
    }
    Ok(())
}

fn show_cmd(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("json", Some('j'))];
    let parsed = Parsed::parse(args, SPECS, "skin show")?;
    if parsed.help {
        print!("{}", help::subcommand("skin"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "skin show")?;

    let mut config = config_cmd::read_config()?;
    if let Some(name) = parsed.at(0) {
        config.popup.theme = name.to_string();
    }
    let system_theme = pliers_wayland::theme::detect();
    let resolved = config.resolve_skin_for(system_theme)?;

    if parsed.has("json") {
        let c = resolved.colors;
        println!(
            "{}",
            ui::json_object(&[
                ("name", ui::json_str(&resolved.name)),
                ("layout", ui::json_str(resolved.layout.as_str())),
                ("show_preedit", resolved.show_preedit.to_string()),
                (
                    "font",
                    resolved
                        .font
                        .as_deref()
                        .map_or("null".to_string(), ui::json_str),
                ),
                ("font_size", format!("{}", resolved.font_size)),
                ("index_size", format!("{}", resolved.index_size)),
                ("radius", format!("{}", resolved.radius)),
                ("item_radius", format!("{}", resolved.item_radius)),
                ("border_width", format!("{}", resolved.border_width)),
                (
                    "colors",
                    ui::json_object(&[
                        ("bg", ui::json_str(&SkinColors::hex(c.bg))),
                        ("fg", ui::json_str(&SkinColors::hex(c.fg))),
                        ("dim", ui::json_str(&SkinColors::hex(c.dim))),
                        ("sel_bg", ui::json_str(&SkinColors::hex(c.sel_bg))),
                        ("sel_fg", ui::json_str(&SkinColors::hex(c.sel_fg))),
                        ("sel_dim", ui::json_str(&SkinColors::hex(c.sel_dim))),
                        ("border", ui::json_str(&SkinColors::hex(c.border))),
                        ("preedit", ui::json_str(&SkinColors::hex(c.preedit))),
                    ]),
                ),
            ])
        );
        return Ok(());
    }

    let c = resolved.colors;
    println!("{}", ui::heading(format!("皮肤详情：{}", resolved.name)));
    println!("{}", ui::row("布局", resolved.layout.as_str()));
    println!(
        "{}",
        ui::row("框内编码", if resolved.show_preedit { "开" } else { "关" })
    );
    println!(
        "{}",
        ui::row("字体", resolved.font.as_deref().unwrap_or("（自动查找）"))
    );
    println!(
        "{}",
        ui::row(
            "字号/圆角",
            format!(
                "字号 {} / 序号 {} / 外圆角 {} / 描边 {}",
                resolved.font_size, resolved.index_size, resolved.radius, resolved.border_width
            )
        )
    );
    if let Some(src) = &resolved.source_path {
        println!("{}", ui::row("皮肤文件", src.display()));
    }
    println!(
        "{}",
        ui::row(
            "配色",
            format!(
                "bg={} fg={} sel_bg={} sel_fg={} border={}",
                SkinColors::hex(c.bg),
                SkinColors::hex(c.fg),
                SkinColors::hex(c.sel_bg),
                SkinColors::hex(c.sel_fg),
                SkinColors::hex(c.border),
            )
        )
    );
    Ok(())
}
