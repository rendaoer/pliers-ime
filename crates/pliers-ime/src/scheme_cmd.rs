//! `pliers scheme`：输入法方案管理（列出 / 一键切换 / 创建自定义方案 / 编辑 / 校验）。

use pliers_engine::custom_scheme;
use pliers_engine::{Config, Engine, SchemeConfig};

use crate::args::{FlagSpec, Parsed};
use crate::client::{self, Reply};
use crate::{config_cmd, help, pick, ui, wizard};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct BuiltinScheme {
    id: &'static str,
    label: &'static str,
    desc: &'static str,
}

const BUILTIN_SCHEMES: &[BuiltinScheme] = &[
    BuiltinScheme {
        id: "full-pinyin",
        label: "全拼",
        desc: "标准全拼（支持整句与模糊音）",
    },
    BuiltinScheme {
        id: "flypy",
        label: "小鹤双拼",
        desc: "双拼 · 小鹤键位",
    },
    BuiltinScheme {
        id: "natural",
        label: "自然码双拼",
        desc: "双拼 · 自然码键位",
    },
    BuiltinScheme {
        id: "mspy",
        label: "微软双拼",
        desc: "双拼 · 微软键位（含分号）",
    },
    BuiltinScheme {
        id: "wubi",
        label: "五笔 / 码表",
        desc: "使用 wubi.db 的码表输入法",
    },
];

pub fn command(args: &[String]) -> Result<()> {
    let Some(sub) = args.first().map(String::as_str) else {
        if wizard::interactive() {
            return interactive_pick();
        }
        print!("{}", help::subcommand("scheme"));
        return Ok(());
    };
    if sub == "-h" || sub == "--help" {
        print!("{}", help::subcommand("scheme"));
        return Ok(());
    }
    let rest = &args[1..];
    match sub {
        "list" | "ls" => list_cmd(rest),
        "use" | "set" => use_cmd(rest),
        "create" | "new" => create_cmd(rest),
        "edit" => edit_cmd(rest),
        "validate" | "check" => validate_cmd(rest),
        "dir" | "path" => {
            println!("{}", custom_scheme::schemes_dir().display());
            Ok(())
        }
        other => {
            let guess = ui::suggest(
                other,
                &["list", "use", "create", "edit", "validate", "dir"],
                2,
            )
            .map(|s| format!("，你是不是想输 `pliers scheme {s}`"))
            .unwrap_or_default();
            Err(format!(
                "不认识的 scheme 子命令 {other:?}{guess}（可用：list / use / create / edit / validate / dir）"
            )
            .into())
        }
    }
}

fn current_scheme_id(config: &Config) -> String {
    match &config.scheme {
        SchemeConfig::FullPinyin { .. } => "full-pinyin".to_string(),
        SchemeConfig::DoublePinyin { layout, .. } => layout.clone(),
        SchemeConfig::Wubi { .. } => "wubi".to_string(),
        SchemeConfig::Custom { name } => name.clone(),
    }
}

fn interactive_pick() -> Result<()> {
    let config = config_cmd::read_config()?;
    let current = current_scheme_id(&config);
    let custom = custom_scheme::list_custom_schemes();

    let mut ids: Vec<String> = Vec::new();
    let mut items: Vec<pick::Item> = Vec::new();
    for b in BUILTIN_SCHEMES {
        ids.push(b.id.to_string());
        items.push(
            pick::Item::new(b.label)
                .detail("内置", b.desc)
                .search_hint(b.id)
                .marked(b.id == current),
        );
    }
    for c in &custom {
        ids.push(c.name.clone());
        items.push(
            pick::Item::new(&c.label)
                .detail(format!("自定义 · {}", c.kind), &c.description)
                .search_hint(&c.name)
                .marked(c.name == current),
        );
    }
    let mut picker = pick::Picker::new("选择输入方案", items).searchable(true);
    if let Some(pos) = ids.iter().position(|id| id == &current) {
        picker.focus(pos);
    }
    let _raw = pick::RawMode::enable()?;
    let Some(idx) = picker.run()? else {
        println!("已取消");
        return Ok(());
    };
    drop(_raw);
    apply_scheme(&ids[idx], false)
}

fn list_cmd(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("json", Some('j'))];
    let parsed = Parsed::parse(args, SPECS, "scheme list")?;
    if parsed.help {
        print!("{}", help::subcommand("scheme"));
        return Ok(());
    }
    parsed.ensure_max_positional(0, "scheme list")?;

    let config = config_cmd::read_config().unwrap_or_default();
    let current = current_scheme_id(&config);
    let custom = custom_scheme::list_custom_schemes();

    if parsed.has("json") {
        let mut arr = Vec::new();
        for b in BUILTIN_SCHEMES {
            arr.push(ui::json_object(&[
                ("name", ui::json_str(b.id)),
                ("label", ui::json_str(b.label)),
                ("builtin", "true".to_string()),
                ("active", (b.id == current).to_string()),
                ("description", ui::json_str(b.desc)),
                ("path", "null".to_string()),
            ]));
        }
        for c in &custom {
            arr.push(ui::json_object(&[
                ("name", ui::json_str(&c.name)),
                ("label", ui::json_str(&c.label)),
                ("builtin", "false".to_string()),
                ("kind", ui::json_str(&c.kind)),
                ("active", (c.name == current).to_string()),
                ("description", ui::json_str(&c.description)),
                ("path", ui::json_str(&c.path.display().to_string())),
            ]));
        }
        println!("{}", ui::json_array(&arr));
        return Ok(());
    }

    println!("{}", ui::heading("内置方案"));
    for b in BUILTIN_SCHEMES {
        let active = if b.id == current {
            ui::good("●")
        } else {
            " ".to_string()
        };
        println!(
            "  {active} {}  {}  {}",
            ui::bold(pick::pad(b.id, 18)),
            pick::pad(b.label, 12),
            ui::dim(b.desc)
        );
    }

    println!();
    println!("{}", ui::heading("自定义方案"));
    if custom.is_empty() {
        println!(
            "  {}",
            ui::dim(format!(
                "暂无自定义方案（目录：{}；新建：`pliers scheme create <名字>`）",
                custom_scheme::schemes_dir().display()
            ))
        );
    } else {
        for c in &custom {
            let active = if c.name == current {
                ui::good("●")
            } else {
                " ".to_string()
            };
            println!(
                "  {active} {}  {}  {}  {}",
                ui::command(pick::pad(&c.name, 18)),
                pick::pad(&c.label, 14),
                ui::dim(pick::pad(&c.kind, 14)),
                ui::dim(&c.description)
            );
        }
    }
    Ok(())
}

fn use_cmd(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("temp", Some('t'))];
    let parsed = Parsed::parse(args, SPECS, "scheme use")?;
    if parsed.help {
        print!("{}", help::subcommand("scheme"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "scheme use")?;
    let Some(name) = parsed.at(0) else {
        if wizard::interactive() {
            return interactive_pick();
        }
        return Err("用法：pliers scheme use <方案名> [--temp]".into());
    };
    apply_scheme(name, parsed.has("temp"))
}

fn apply_scheme(name: &str, temp: bool) -> Result<()> {
    // 1. 内置快捷名
    let updates: Vec<(&str, String)> = match name {
        "full-pinyin" | "pinyin" => vec![("scheme.kind", "full-pinyin".into())],
        "natural" | "flypy" | "mspy" => vec![
            ("scheme.kind", "double-pinyin".into()),
            ("scheme.layout", name.into()),
        ],
        "wubi" => vec![("scheme.kind", "wubi".into())],
        other => {
            // 2. 自定义方案：先加载校验一遍，确保不把错误方案写进主配置
            let _ = custom_scheme::load(other)?;
            vec![
                ("scheme.kind", "custom".into()),
                ("scheme.name", other.into()),
            ]
        }
    };

    if temp {
        for (key, val) in &updates {
            let req = format!("set {key} {val}");
            client::remote(
                &req,
                "没在跑时不能使用 `--temp`，请去掉 `--temp` 直接写配置文件",
            )?;
        }
        return Ok(());
    }

    let path = pliers_engine::config::config_path();
    if pliers_engine::config::config_is_read_only(&path) {
        return Err(format!(
            "{} 是只读文件，无法写回。临时切换请用：`pliers scheme use {name} --temp`",
            path.display()
        )
        .into());
    }
    for (key, val) in &updates {
        pliers_engine::config::write_setting(&path, key, val)?;
    }
    println!("{} 已切换输入方案为 {}", ui::good("✓"), ui::bold(name));
    match client::ask("reload") {
        Ok(Reply::Done(payload)) => {
            let fields = client::Fields::parse(&payload);
            println!("  正在跑的实例已重载：{}", client::status_summary(&fields));
        }
        Ok(Reply::Failed(msg)) => println!("  （配置已写入，但实例重载报错：{msg}）"),
        Err(_) => println!("  （当前没有运行中的实例，下次启动生效）"),
    }
    Ok(())
}

fn create_cmd(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[
        FlagSpec::value("kind", Some('k')),
        FlagSpec::switch("force", Some('f')),
    ];
    let parsed = Parsed::parse(args, SPECS, "scheme create")?;
    if parsed.help {
        print!("{}", help::subcommand("scheme"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "scheme create")?;
    let Some(name) = parsed.at(0) else {
        return Err(
            "用法：pliers scheme create <名字> [--kind table|double-pinyin|full-pinyin]".into(),
        );
    };
    let kind = parsed.value("kind").unwrap_or("table");
    let content = custom_scheme::scheme_template(name, kind)?;
    let path = custom_scheme::scheme_file_path(name);
    if path.exists() && !parsed.has("force") {
        return Err(format!("{} 已经存在（要覆盖请加 --force）", path.display()).into());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, content)?;
    println!("{} 已生成自定义输入方案：{}", ui::good("✓"), path.display());
    let sample = match kind {
        "table" => "alpha",
        "double-pinyin" => "nihc",
        _ => "zongguo",
    };
    println!(
        "  编辑方案：{}    立即试打：{}    启用：{}",
        ui::command(format!("pliers scheme edit {name}")),
        ui::command(format!("pliers lookup {sample} -s {name}")),
        ui::command(format!("pliers scheme use {name}")),
    );
    Ok(())
}

fn edit_cmd(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[], "scheme edit")?;
    if parsed.help {
        print!("{}", help::subcommand("scheme"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "scheme edit")?;
    let name = match parsed.at(0) {
        Some(n) => n.to_string(),
        None => match config_cmd::read_config()?.scheme {
            SchemeConfig::Custom { name } if !name.is_empty() => name,
            _ => return Err("请指定自定义方案名：`pliers scheme edit <名字>`".into()),
        },
    };
    let path = custom_scheme::scheme_file_path(&name);
    if !path.is_file() {
        return Err(format!(
            "自定义方案文件不存在：{}\n先新建一个：`pliers scheme create {name}`",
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
            let fields = client::Fields::parse(&payload);
            println!(
                "{} 已保存并重载实例：{}",
                ui::good("✓"),
                client::status_summary(&fields)
            );
        }
        Ok(Reply::Failed(msg)) => println!("{} 已保存，但实例重载报错：{msg}", ui::warn("!")),
        Err(_) => println!("已保存"),
    }
    Ok(())
}

fn validate_cmd(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[], "scheme validate")?;
    if parsed.help {
        print!("{}", help::subcommand("scheme"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "scheme validate")?;
    let Some(name) = parsed.at(0) else {
        return Err("用法：pliers scheme validate <方案名|路径>".into());
    };
    let (file, path) = custom_scheme::load(name)?;
    let mut cfg = config_cmd::read_config().unwrap_or_default();
    cfg.scheme = SchemeConfig::Custom {
        name: path.display().to_string(),
    };
    let engine = Engine::from_config(&cfg)?;
    println!(
        "{} 方案校验通过：{}（类型 {}，文件 {}）",
        ui::good("✓"),
        ui::bold(engine.scheme_label()),
        file.kind,
        path.display()
    );
    Ok(())
}
