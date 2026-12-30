//! `pliers scheme`：输入法方案管理（全屏交互页 / 列出 / 切换 / 创建 / 编辑 / 校验）。

use pliers_engine::custom_scheme;
use pliers_engine::{Config, Engine, SchemeConfig};
use serde_json::json;

use crate::cli::{SchemeArgs, SchemeSub};
use crate::client::{self, Reply};
use crate::tui::{DetailLine, Feedback, Hotkey, ListEntry, ListPageSpec, PageEvent, Session, Tone};
use crate::{config_cmd, ui};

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
        desc: "标准全拼（支持整句拼词与模糊音）",
    },
    BuiltinScheme {
        id: "flypy",
        label: "小鹤双拼",
        desc: "双拼 · 小鹤键位（两键一字，节奏紧凑）",
    },
    BuiltinScheme {
        id: "natural",
        label: "自然码双拼",
        desc: "双拼 · 自然码键位（直观易上手）",
    },
    BuiltinScheme {
        id: "mspy",
        label: "微软双拼",
        desc: "双拼 · 微软键位（含分号作 ing）",
    },
    BuiltinScheme {
        id: "wubi",
        label: "五笔 / 码表",
        desc: "使用 wubi.db 的码表输入法（五笔 / 郑码 / 仓颉）",
    },
];

pub fn command(args: &SchemeArgs) -> Result<()> {
    match &args.command {
        None => {
            if ui::is_interactive() {
                interactive_pick()
            } else {
                list_cmd(false)
            }
        }
        Some(SchemeSub::List { json }) => list_cmd(*json),
        Some(SchemeSub::Use { name, temp }) => match name.as_deref() {
            Some(n) => apply_scheme(n, *temp),
            None if ui::is_interactive() => interactive_pick(),
            None => Err("用法：pliers scheme use <方案名> [--temp]".into()),
        },
        Some(SchemeSub::Create { name, kind, force }) => create_cmd(name, kind, *force),
        Some(SchemeSub::Edit { name }) => edit_cmd(name.as_deref()),
        Some(SchemeSub::Validate { name }) => validate_cmd(name),
        Some(SchemeSub::Dir) => {
            println!("{}", custom_scheme::schemes_dir().display());
            Ok(())
        }
    }
}

fn current_scheme_id(config: &Config, temp: bool) -> String {
    let path = pliers_engine::config::config_path();
    if (temp || pliers_engine::config::config_is_read_only(&path))
        && let Ok(Reply::Done(payload)) = client::ask("status")
    {
        let fields = client::Fields::parse(&payload);
        match fields.get("kind") {
            "full-pinyin" => return "full-pinyin".to_string(),
            "double-pinyin" if !fields.get("layout").is_empty() => {
                return fields.get("layout").to_string();
            }
            "wubi" => return "wubi".to_string(),
            "custom" if !fields.get("name").is_empty() => {
                return fields.get("name").to_string();
            }
            _ => {}
        }
    }
    match &config.scheme {
        SchemeConfig::FullPinyin { .. } => "full-pinyin".to_string(),
        SchemeConfig::DoublePinyin { layout, .. } => layout.clone(),
        SchemeConfig::Wubi { .. } => "wubi".to_string(),
        SchemeConfig::Custom { name } => name.clone(),
    }
}

fn target_hint(temp: bool) -> &'static str {
    if temp {
        "运行中实例内存（--temp，重启恢复）"
    } else if pliers_engine::config::config_is_read_only(&pliers_engine::config::config_path()) {
        "只读配置 · 修改运行中实例内存（重启恢复）"
    } else {
        "配置文件（自动热重载）"
    }
}

fn interactive_pick() -> Result<()> {
    crate::hub::run(
        crate::hub::HubTab::Scheme,
        config_cmd::Target::File,
        false,
        None,
    )
}

pub(crate) fn run_in_session(
    session: &mut Session,
    cursor: &mut usize,
    temp: bool,
) -> Result<crate::hub::TabOutcome> {
    let mut first_render = *cursor == 0;
    let mut feedback: Option<Feedback> = None;

    let hotkeys = [Hotkey {
        key: ' ',
        label: "立即切换",
        allow_all: false,
    }];

    loop {
        let config = config_cmd::read_config().unwrap_or_default();
        let current = current_scheme_id(&config, temp);
        let custom = custom_scheme::list_custom_schemes();

        let mut ids: Vec<String> = Vec::new();
        let mut entries: Vec<ListEntry> = Vec::new();

        for b in BUILTIN_SCHEMES {
            ids.push(b.id.to_string());
            let active = b.id == current;
            entries.push(ListEntry {
                label: b.label.to_string(),
                badge: "内置".to_string(),
                badge_tone: if active { Tone::Good } else { Tone::Accent },
                summary: b.desc.to_string(),
                search_text: b.id.to_string(),
                active,
                detail_title: format!("{}（{}）", b.label, b.id),
                detail_lines: vec![
                    DetailLine::kv("方案标识", b.id, Tone::Accent),
                    DetailLine::kv("来源", "内置方案", Tone::Normal),
                    DetailLine::kv(
                        "状态",
                        if active { "当前生效" } else { "未启用" },
                        if active { Tone::Good } else { Tone::Muted },
                    ),
                    DetailLine::Blank,
                    DetailLine::section("方案说明"),
                    DetailLine::text(b.desc),
                ],
            });
        }
        for c in &custom {
            ids.push(c.name.clone());
            let active = c.name == current;
            entries.push(ListEntry {
                label: c.label.clone(),
                badge: format!("自定义 · {}", c.kind),
                badge_tone: if active { Tone::Good } else { Tone::Warn },
                summary: c.description.clone(),
                search_text: c.name.clone(),
                active,
                detail_title: format!("{}（{}）", c.label, c.name),
                detail_lines: vec![
                    DetailLine::kv("方案名", &c.name, Tone::Accent),
                    DetailLine::kv("类型", &c.kind, Tone::Warn),
                    DetailLine::kv("文件", c.path.display().to_string(), Tone::Muted),
                    DetailLine::Blank,
                    DetailLine::section("方案说明"),
                    DetailLine::text(&c.description),
                ],
            });
        }

        if first_render {
            if let Some(pos) = ids.iter().position(|id| id == &current) {
                *cursor = pos;
            }
            first_render = false;
        }

        let status = format!(
            "当前生效：{current}  ·  自定义方案目录：{}",
            custom_scheme::schemes_dir().display()
        );
        let spec = ListPageSpec {
            title: "输入方案管理",
            subtitle: target_hint(temp),
            status_line: &status,
            list_title: "内置与自定义方案",
            detail_panel_title: "方案详情",
            feedback: feedback.as_ref(),
            entries: &entries,
            hotkeys: &hotkeys,
            searchable: true,
            checkbox_style: false,
            enter_label: Some("切换"),
            tabs: Some((crate::hub::TAB_LABELS, crate::hub::HubTab::Scheme.index())),
        };

        let idx = match session.run_list_page(&spec, cursor)? {
            PageEvent::Select(i) | PageEvent::Hotkey { index: i, .. } => i,
            PageEvent::SwitchTab(next) => return Ok(Some(next)),
            PageEvent::Quit => return Ok(None),
        };
        *cursor = idx;
        feedback = Some(match apply_scheme_message(&ids[idx], temp) {
            Ok(msg) => Feedback::ok(msg),
            Err(e) => Feedback::err(e.to_string()),
        });
    }
}

fn list_cmd(as_json: bool) -> Result<()> {
    let config = config_cmd::read_config().unwrap_or_default();
    let current = current_scheme_id(&config, false);
    let custom = custom_scheme::list_custom_schemes();

    if as_json {
        let mut arr = Vec::new();
        for b in BUILTIN_SCHEMES {
            arr.push(json!({
                "name": b.id,
                "label": b.label,
                "builtin": true,
                "active": b.id == current,
                "description": b.desc,
                "path": null,
            }));
        }
        for c in &custom {
            arr.push(json!({
                "name": c.name,
                "label": c.label,
                "builtin": false,
                "kind": c.kind,
                "active": c.name == current,
                "description": c.description,
                "path": c.path.display().to_string(),
            }));
        }
        println!("{}", serde_json::to_string(&arr)?);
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
            ui::bold(ui::pad(b.id, 18)),
            ui::pad(b.label, 12),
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
                ui::command(ui::pad(&c.name, 18)),
                ui::pad(&c.label, 14),
                ui::dim(ui::pad(&c.kind, 14)),
                ui::dim(&c.description)
            );
        }
    }
    Ok(())
}

fn apply_scheme(name: &str, temp: bool) -> Result<()> {
    let msg = apply_scheme_message(name, temp)?;
    println!("{} {msg}", ui::good("✓"));
    Ok(())
}

fn apply_scheme_message(name: &str, temp: bool) -> Result<String> {
    let updates: Vec<(&str, String)> = match name {
        "full-pinyin" | "pinyin" => vec![("scheme.kind", "full-pinyin".into())],
        "natural" | "flypy" | "mspy" => vec![
            ("scheme.kind", "double-pinyin".into()),
            ("scheme.layout", name.into()),
        ],
        "wubi" => vec![("scheme.kind", "wubi".into())],
        other => {
            let _ = custom_scheme::load(other)?;
            vec![
                ("scheme.kind", "custom".into()),
                ("scheme.name", other.into()),
            ]
        }
    };

    let path = pliers_engine::config::config_path();
    let read_only = pliers_engine::config::config_is_read_only(&path);
    if temp || read_only {
        for (key, val) in &updates {
            let req = format!("set {key} {val}");
            match client::ask(&req) {
                Ok(Reply::Done(_)) => {}
                Ok(Reply::Failed(msg)) => return Err(msg.into()),
                Err(_) => {
                    return Err(if read_only && !temp {
                        format!(
                            "{} 是只读文件，无法落盘，且没有运行中的实例可改内存",
                            path.display()
                        )
                    } else {
                        "没在跑时不能使用 `--temp`，请去掉 `--temp` 直接写配置文件".to_string()
                    }
                    .into());
                }
            }
        }
        return Ok(if read_only && !temp {
            format!("已切换运行中实例方案为 {name}（只读配置未落盘）")
        } else {
            format!("已临时切换输入方案为 {name}")
        });
    }

    for (key, val) in &updates {
        pliers_engine::config::write_setting(&path, key, val)?;
    }
    let suffix = match client::ask("reload") {
        Ok(Reply::Done(_)) => "（已热重载）".to_string(),
        Ok(Reply::Failed(msg)) => format!("（已写入，但实例重载报错：{msg}）"),
        Err(_) => "（当前没有运行中的实例，下次启动生效）".to_string(),
    };
    Ok(format!("已切换输入方案为 {name}{suffix}"))
}

fn create_cmd(name: &str, kind: &str, force: bool) -> Result<()> {
    let content = custom_scheme::scheme_template(name, kind)?;
    let path = custom_scheme::scheme_file_path(name);
    if path.exists() && !force {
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

fn edit_cmd(name: Option<&str>) -> Result<()> {
    let name = match name {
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

fn validate_cmd(name: &str) -> Result<()> {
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
