//! `pliers skin`：候选框皮肤管理（全屏交互页 / 列出 / 切换 / 创建 / 编辑 / 查看详情）。

use pliers_engine::skin::{self, PopupLayout, SkinColors};
use serde_json::json;

use crate::cli::{SkinArgs, SkinSub};
use crate::client::{self, Fields, Reply};
use crate::tui::{DetailLine, Feedback, Hotkey, ListEntry, ListPageSpec, PageEvent, Session, Tone};
use crate::{config_cmd, ui};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn command(args: &SkinArgs) -> Result<()> {
    match &args.command {
        None => {
            if ui::is_interactive() {
                interactive_pick()
            } else {
                list_cmd(false)
            }
        }
        Some(SkinSub::List { json }) => list_cmd(*json),
        Some(SkinSub::Use { name, temp }) => match name.as_deref() {
            Some(n) => apply_skin(n, *temp),
            None if ui::is_interactive() => interactive_pick(),
            None => Err("用法：pliers skin use <皮肤名> [--temp]".into()),
        },
        Some(SkinSub::Create {
            name,
            from,
            layout,
            force,
        }) => create_cmd(name, from, layout, *force),
        Some(SkinSub::Edit { name }) => edit_cmd(name.as_deref()),
        Some(SkinSub::Show { name, json }) => show_cmd(name.as_deref(), *json),
        Some(SkinSub::Dir) => {
            println!("{}", skin::skins_dir().display());
            Ok(())
        }
    }
}

fn current_skin_name(config: &pliers_engine::Config, temp: bool) -> String {
    let path = pliers_engine::config::config_path();
    if (temp || pliers_engine::config::config_is_read_only(&path))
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
        crate::hub::HubTab::Skin,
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
    let system_theme = pliers_wayland::theme::detect();

    let hotkeys = [Hotkey {
        key: ' ',
        label: "立即切换",
        allow_all: false,
    }];

    loop {
        let base_config = config_cmd::read_config().unwrap_or_default();
        let current = current_skin_name(&base_config, temp);
        let skins = skin::list_skins();

        let entries: Vec<ListEntry> = skins
            .iter()
            .map(|entry| {
                let active = entry.name == current;
                let tag = if entry.builtin { "内置" } else { "自定义" };
                let mut detail_lines = vec![
                    DetailLine::kv("皮肤名称", &entry.name, Tone::Accent),
                    DetailLine::kv("来源", tag, Tone::Normal),
                    DetailLine::kv("默认布局", entry.layout.as_str(), Tone::Normal),
                    DetailLine::kv(
                        "状态",
                        if active { "当前生效" } else { "未启用" },
                        if active { Tone::Good } else { Tone::Muted },
                    ),
                    DetailLine::Blank,
                    DetailLine::section("皮肤说明"),
                    DetailLine::text(&entry.description),
                ];

                let mut preview_cfg = base_config.clone();
                preview_cfg.popup.theme = entry.name.clone();
                if let Ok(resolved) = preview_cfg.resolve_skin_for(system_theme) {
                    let c = resolved.colors;
                    detail_lines.push(DetailLine::Blank);
                    detail_lines.push(DetailLine::section("配色与尺寸预览"));
                    detail_lines.push(DetailLine::kv(
                        "字号 / 圆角",
                        format!(
                            "字号 {} · 序号 {} · 圆角 {} · 描边 {}",
                            resolved.font_size,
                            resolved.index_size,
                            resolved.radius,
                            resolved.border_width
                        ),
                        Tone::Normal,
                    ));
                    detail_lines.push(DetailLine::kv(
                        "背景 / 前景",
                        format!("{} / {}", SkinColors::hex(c.bg), SkinColors::hex(c.fg)),
                        Tone::Muted,
                    ));
                    detail_lines.push(DetailLine::kv(
                        "选中胶囊",
                        format!(
                            "{} / {}",
                            SkinColors::hex(c.sel_bg),
                            SkinColors::hex(c.sel_fg)
                        ),
                        Tone::Muted,
                    ));
                    detail_lines.push(DetailLine::kv(
                        "边框 / 预编辑",
                        format!(
                            "{} / {}",
                            SkinColors::hex(c.border),
                            SkinColors::hex(c.preedit)
                        ),
                        Tone::Muted,
                    ));
                }
                if let Some(p) = &entry.path {
                    detail_lines.push(DetailLine::Blank);
                    detail_lines.push(DetailLine::kv("文件", p.display().to_string(), Tone::Muted));
                }

                ListEntry {
                    label: entry.name.clone(),
                    badge: format!("{tag} · {}", entry.layout.as_str()),
                    badge_tone: if active { Tone::Good } else { Tone::Accent },
                    summary: entry.description.clone(),
                    search_text: format!("{} {tag}", entry.name),
                    active,
                    detail_title: format!("皮肤详情 · {}", entry.name),
                    detail_lines,
                }
            })
            .collect();

        if first_render {
            if let Some(pos) = skins.iter().position(|e| e.name == current) {
                *cursor = pos;
            }
            first_render = false;
        }

        let status = format!(
            "当前生效：{current}  ·  自定义皮肤目录：{}",
            skin::skins_dir().display()
        );
        let spec = ListPageSpec {
            title: "候选框皮肤管理",
            subtitle: target_hint(temp),
            status_line: &status,
            list_title: "内置与自定义皮肤",
            detail_panel_title: "皮肤详情与配色",
            feedback: feedback.as_ref(),
            entries: &entries,
            hotkeys: &hotkeys,
            searchable: true,
            checkbox_style: false,
            enter_label: Some("切换"),
            tabs: Some((crate::hub::TAB_LABELS, crate::hub::HubTab::Skin.index())),
        };

        let idx = match session.run_list_page(&spec, cursor)? {
            PageEvent::Select(i) | PageEvent::Hotkey { index: i, .. } => i,
            PageEvent::SwitchTab(next) => return Ok(Some(next)),
            PageEvent::Quit => return Ok(None),
        };
        *cursor = idx;
        feedback = Some(match apply_skin_message(&skins[idx].name, temp) {
            Ok(msg) => Feedback::ok(msg),
            Err(e) => Feedback::err(e.to_string()),
        });
    }
}

fn list_cmd(as_json: bool) -> Result<()> {
    let config = config_cmd::read_config().unwrap_or_default();
    let current = current_skin_name(&config, false);
    let entries = skin::list_skins();

    if as_json {
        let arr: Vec<_> = entries
            .iter()
            .map(|e| {
                json!({
                    "name": e.name,
                    "active": e.name == current,
                    "builtin": e.builtin,
                    "layout": e.layout.as_str(),
                    "description": e.description,
                    "path": e.path.as_ref().map(|p| p.display().to_string()),
                })
            })
            .collect();
        println!("{}", serde_json::to_string(&arr)?);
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
            ui::dim(ui::pad("内置", 6))
        } else {
            ui::command(ui::pad("自定义", 6))
        };
        println!(
            "  {active} {}  {badge}  {}  {}",
            ui::bold(ui::pad(&entry.name, 20)),
            ui::dim(ui::pad(entry.layout.as_str(), 10)),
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

fn apply_skin(name: &str, temp: bool) -> Result<()> {
    let msg = apply_skin_message(name, temp)?;
    println!("{} {msg}", ui::good("✓"));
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
                format!("已切换运行中实例皮肤为 {name}（只读配置未落盘）")
            } else {
                format!("已临时切换候选框皮肤为 {name}")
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
    Ok(format!("已切换皮肤为 {name}{suffix}"))
}

fn create_cmd(name: &str, base: &str, layout_raw: &str, force: bool) -> Result<()> {
    if SkinColors::builtin(base).is_none() {
        return Err(format!(
            "--from 的基准主题 {base:?} 不存在（可选：{}）",
            skin::BUILTIN_THEMES.join(" / ")
        )
        .into());
    }
    let layout = PopupLayout::parse(layout_raw)?;
    let path = skin::skin_file_path(name);
    if path.exists() && !force {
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

fn edit_cmd(name: Option<&str>) -> Result<()> {
    let name = match name {
        Some(n) => n.to_string(),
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

fn show_cmd(name: Option<&str>, as_json: bool) -> Result<()> {
    let mut config = config_cmd::read_config()?;
    if let Some(n) = name {
        config.popup.theme = n.to_string();
    }
    let system_theme = pliers_wayland::theme::detect();
    let resolved = config.resolve_skin_for(system_theme)?;

    if as_json {
        let c = resolved.colors;
        let out = json!({
            "name": resolved.name,
            "layout": resolved.layout.as_str(),
            "show_preedit": resolved.show_preedit,
            "preedit_pinyin": resolved.preedit_pinyin,
            "shadow": resolved.shadow,
            "font": resolved.font,
            "font_size": resolved.font_size,
            "index_size": resolved.index_size,
            "radius": resolved.radius,
            "item_radius": resolved.item_radius,
            "border_width": resolved.border_width,
            "colors": {
                "bg": SkinColors::hex(c.bg),
                "fg": SkinColors::hex(c.fg),
                "dim": SkinColors::hex(c.dim),
                "sel_bg": SkinColors::hex(c.sel_bg),
                "sel_fg": SkinColors::hex(c.sel_fg),
                "sel_dim": SkinColors::hex(c.sel_dim),
                "border": SkinColors::hex(c.border),
                "preedit": SkinColors::hex(c.preedit),
            },
        });
        println!("{}", serde_json::to_string(&out)?);
        return Ok(());
    }

    let c = resolved.colors;
    println!("{}", ui::heading(format!("皮肤详情：{}", resolved.name)));
    println!("{}", ui::row("布局", resolved.layout.as_str()));
    println!(
        "{}",
        ui::row(
            "框内编码",
            if resolved.show_preedit {
                if resolved.preedit_pinyin {
                    "开（附双拼解码拼音提示）"
                } else {
                    "开"
                }
            } else {
                "关"
            }
        )
    );
    println!(
        "{}",
        ui::row("柔和阴影", if resolved.shadow { "开" } else { "关" })
    );
    let font_label = match resolved.font.as_deref() {
        Some(name) => name.to_string(),
        None => match pliers_popup::default_chinese_font() {
            Some(default) => format!("自动（{default}）"),
            None => "（自动查找）".to_string(),
        },
    };
    println!("{}", ui::row("字体", font_label));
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
