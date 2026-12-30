//! `pliers config` 全屏双栏交互式配置面板与字体/选项编辑子页。

use std::io::IsTerminal;

use super::line::line_interactive;
use super::{ACTIONS, Result, Target, read_config, write_config_setting};
use crate::client::{self, Fields, Reply};
use crate::settings::{self, SettingSpec, ValueKind};
use crate::tui::{
    ChoiceItem, DetailLine, Feedback, Hotkey, ListEntry, ListPageSpec, PageEvent, Session, Tone,
};
use crate::ui;

pub(super) fn set_single_interactive(target: Target, key: &str) -> Result<()> {
    let Some(spec) = settings::find(key) else {
        return Err(settings::with_key_hint(format!("不认识的配置项 {key:?}"), key).into());
    };
    if !ui::is_interactive() {
        return Err(format!(
            "缺少配置值：用法 `pliers config set {key} <值>{}`（可选：{}）",
            if target == Target::Runtime {
                " --temp"
            } else {
                ""
            },
            spec.options_hint()
        )
        .into());
    }

    let fields = load_fields(target)?;
    let current = fields.get(spec.status_field).to_string();
    let mut session = Session::enter()?;
    let Some(value) = edit_setting_in_session(&mut session, target, spec, &current)? else {
        drop(session);
        println!("已取消");
        return Ok(());
    };
    drop(session);
    if value == current {
        println!("没改：还是 {}", spec.display_value(&current));
        return Ok(());
    }
    let send_val = if key == "popup.font" && value.trim().is_empty() {
        "auto"
    } else {
        value.as_str()
    };
    match target {
        Target::File => write_config_setting(key, send_val),
        Target::Runtime => {
            let req = format!("set {key} {send_val}");
            client::remote(&req, "连不上运行中的实例")
        }
    }
}

fn edit_setting_in_session(
    session: &mut Session,
    target: Target,
    spec: &SettingSpec,
    current: &str,
) -> Result<Option<String>> {
    let shown = menu_value(spec, current);
    let item_title = format!("{}（{}）  当前：{shown}", spec.label, spec.key);
    if spec.key == "popup.font" {
        return edit_font_in_session(session, target, spec, current, &item_title);
    }
    match spec.kind {
        ValueKind::Choice(allowed) => {
            let choices: Vec<ChoiceItem> = allowed
                .iter()
                .map(|val| ChoiceItem {
                    label: spec.choice_label(val),
                    desc: spec.choice_desc(val).to_string(),
                    active: *val == current,
                })
                .collect();
            let initial = allowed.iter().position(|v| *v == current).unwrap_or(0);
            let picked = session.select_page(
                "交互式设置",
                target_label(target),
                &item_title,
                spec.desc,
                &choices,
                initial,
            )?;
            Ok(picked.map(|i| allowed[i].to_string()))
        }
        ValueKind::Text => Ok(session.input_page(
            "交互式设置",
            target_label(target),
            &item_title,
            spec.desc,
            current,
        )?),
    }
}

/// 候选框字体专用交互选择器：自动列出系统可用中文字体，同时支持手输自定义字体名或路径
fn edit_font_in_session(
    session: &mut Session,
    target: Target,
    spec: &SettingSpec,
    current: &str,
    item_title: &str,
) -> Result<Option<String>> {
    let installed = pliers_popup::list_chinese_fonts();
    let default_name = installed
        .iter()
        .find(|f| f.is_default)
        .map(|f| f.family.as_str())
        .unwrap_or("系统默认");

    let mut choices = Vec::with_capacity(installed.len() + 2);
    let mut values: Vec<Option<String>> = Vec::with_capacity(installed.len() + 2);

    let is_auto = current.trim().is_empty() || current.trim().eq_ignore_ascii_case("auto");
    choices.push(ChoiceItem {
        label: "自动选择（推荐）".to_string(),
        desc: format!("遵循系统配置与内置中文无衬线优先级（当前自动选用：{default_name}）"),
        active: is_auto,
    });
    values.push(Some(String::new()));

    for font in &installed {
        let active = !is_auto && font.family.eq_ignore_ascii_case(current.trim());
        choices.push(ChoiceItem {
            label: font.family.clone(),
            desc: font.style_hint.clone(),
            active,
        });
        values.push(Some(font.family.clone()));
    }

    let custom_active = !is_auto
        && !installed
            .iter()
            .any(|f| f.family.eq_ignore_ascii_case(current.trim()));
    choices.push(ChoiceItem {
        label: "手动输入字体名或文件路径…".to_string(),
        desc: "输入任意系统字体家族名或 .ttf / .otf / .ttc 字体文件路径".to_string(),
        active: custom_active,
    });
    values.push(None);

    let initial = choices.iter().position(|c| c.active).unwrap_or(0);
    let Some(idx) = session.select_page(
        "交互式设置",
        target_label(target),
        item_title,
        spec.desc,
        &choices,
        initial,
    )?
    else {
        return Ok(None);
    };

    match &values[idx] {
        Some(val) => Ok(Some(val.clone())),
        None => Ok(session.input_page(
            "交互式设置",
            target_label(target),
            item_title,
            "输入字体家族名（如 Noto Sans CJK SC / LXGW WenKai）或字体文件绝对路径，留空恢复自动",
            current,
        )?),
    }
}

/// 供 `pliers config` 按 Space 快速循环切换的精简字体列表（自动 + 系统简体/通用中文字体）
fn quick_font_cycle_values(installed: &[pliers_popup::FontInfo]) -> Vec<String> {
    let mut out = vec![String::new()];
    for f in installed {
        let low = f.family.to_ascii_lowercase();
        if low.contains("unifont")
            || low.ends_with(" tc")
            || low.ends_with(" hk")
            || low.ends_with(" jp")
            || low.ends_with(" kr")
        {
            continue;
        }
        out.push(f.family.clone());
    }
    if out.len() == 1 {
        for f in installed.iter().take(6) {
            out.push(f.family.clone());
        }
    }
    out
}

/// 仅用于全屏菜单，命令行与配置文件继续使用原值。
fn menu_value(spec: &SettingSpec, raw: &str) -> String {
    match (spec.key, raw) {
        ("scheme.kind", "full-pinyin") => "全拼",
        ("scheme.kind", "double-pinyin") => "双拼",
        ("scheme.kind", "wubi") => "五笔 / 码表",
        ("scheme.kind", "custom") => "自定义",
        ("scheme.layout", "none") => "未指定",
        ("scheme.layout", v) if !v.is_empty() => ui::layout_name(v),
        ("engine.toggle_keys", "ctrl+space") => "Ctrl+空格",
        ("engine.toggle_keys", "shift") => "Shift",
        ("engine.toggle_keys", "lshift") => "左 Shift",
        ("engine.toggle_keys", "rshift") => "右 Shift",
        ("engine.toggle_keys", "ctrl+space,shift") => "Ctrl+空格 或 Shift",
        ("engine.start_mode", "chinese") => "中文",
        ("engine.start_mode", "english") => "英文",
        ("engine.page_keys", "arrows,page") => "↑↓ / PgUp·PgDn",
        ("engine.page_keys", "arrows,page,tab") => "↑↓ / PgUp·PgDn / Tab",
        ("engine.page_keys", "page,tab") => "PgUp·PgDn / Tab",
        ("engine.page_keys", "arrows,page,bracket") => "↑↓ / PgUp·PgDn / [ ]",
        ("engine.page_keys", "arrows,page,minus_equal") => "↑↓ / PgUp·PgDn / - =",
        ("engine.page_keys", "arrows,page,comma_period") => "↑↓ / PgUp·PgDn / , .",
        ("engine.left_right", "cursor") => "移动光标",
        ("engine.left_right", "candidate") => "切换候选",
        ("popup.theme", "auto") => "跟随系统",
        ("popup.theme" | "popup.theme_light", "light") => "浅色",
        ("popup.theme" | "popup.theme_dark", "dark") => "深色",
        ("popup.layout", "horizontal") => "横排",
        ("popup.layout", "vertical") => "竖排",
        _ => return spec.display_value(raw),
    }
    .to_string()
}

pub fn build_entries(fields: &Fields) -> Vec<ListEntry> {
    let mut entries: Vec<ListEntry> = settings::SETTINGS
        .iter()
        .map(|spec| {
            let raw = fields.get(spec.status_field);
            let shown = menu_value(spec, raw);
            let tone = match raw {
                "true" => Tone::Good,
                "false" | "" => Tone::Muted,
                _ => Tone::Accent,
            };
            let mut detail_lines = vec![
                DetailLine::text(spec.desc),
                DetailLine::kv("当前值", shown.clone(), tone),
                DetailLine::kv("配置键", spec.key, Tone::Muted),
            ];
            // 选项较多时只解释当前值，完整列表与字体枚举留到编辑时。
            if spec.key == "popup.font" {
                let actual = fields.get("popup_font_actual");
                if !actual.is_empty() {
                    detail_lines.push(DetailLine::kv("实际字体", actual, Tone::Normal));
                }
            } else if let ValueKind::Choice(allowed) = spec.kind {
                detail_lines.push(DetailLine::Blank);
                if allowed.len() <= 4 && allowed.iter().any(|v| spec.choice_desc(v) != spec.desc) {
                    for &val in allowed {
                        detail_lines.push(DetailLine::option(
                            menu_value(spec, val),
                            spec.choice_desc(val),
                            val == raw,
                        ));
                    }
                } else if allowed.contains(&raw) && spec.choice_desc(raw) != spec.desc {
                    detail_lines.push(DetailLine::text(spec.choice_desc(raw)));
                }
            }
            ListEntry {
                label: spec.label.to_string(),
                badge: shown,
                badge_tone: tone,
                summary: spec.desc.to_string(),
                search_text: format!("{} {}", spec.key, spec.group),
                active: raw == "true",
                detail_title: spec.label.to_string(),
                detail_lines,
            }
        })
        .collect();

    for &(cmd, label, desc) in ACTIONS {
        entries.push(ListEntry {
            label: label.to_string(),
            badge: "操作".to_string(),
            badge_tone: Tone::Warn,
            summary: desc.to_string(),
            search_text: cmd.to_string(),
            active: false,
            detail_title: label.to_string(),
            detail_lines: vec![
                DetailLine::kv("快捷动作", cmd, Tone::Warn),
                DetailLine::Blank,
                DetailLine::text(desc),
            ],
        });
    }
    entries
}

pub(super) fn load_fields(target: Target) -> Result<Fields> {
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
                "`--temp` 改的是正在跑的实例；改配置文件请去掉 `--temp`",
            )
            .into()),
        },
    }
}

pub(super) fn target_label(target: Target) -> &'static str {
    if target == Target::File
        && pliers_engine::config::config_is_read_only(&pliers_engine::config::config_path())
    {
        "只读配置 · 修改运行中实例内存（重启恢复）"
    } else {
        target.label()
    }
}

pub fn interactive(target: Target) -> Result<()> {
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        return crate::hub::run(crate::hub::HubTab::Config, target, false, None);
    }
    line_interactive(target)
}

pub(crate) fn page_spec<'a>(
    entries: &'a [ListEntry],
    summary: &'a str,
    subtitle: &'a str,
    feedback: Option<&'a Feedback>,
) -> ListPageSpec<'a> {
    ListPageSpec {
        title: "配置管理",
        subtitle,
        status_line: summary,
        list_title: "配置项",
        detail_panel_title: "设置说明",
        feedback,
        entries,
        hotkeys: &[Hotkey {
            key: ' ',
            label: "快速切换",
            allow_all: false,
        }],
        searchable: true,
        checkbox_style: false,
        enter_label: Some("编辑"),
        tabs: Some((crate::hub::TAB_LABELS, crate::hub::HubTab::Config.index())),
    }
}

pub(crate) fn run_in_session(
    session: &mut Session,
    nav: &mut crate::tui::ListNav,
    target: Target,
) -> Result<crate::hub::TabOutcome> {
    let mut fields = load_fields(target)?;
    let mut feedback: Option<Feedback> = None;

    loop {
        let entries = build_entries(&fields);
        let summary = client::status_summary(&fields);
        let spec = page_spec(&entries, &summary, target_label(target), feedback.as_ref());

        let (choice, quick) = match session.run_grouped_page(&spec, nav)? {
            PageEvent::Select(i) => (i, false),
            PageEvent::Hotkey { index, .. } => (index, true),
            PageEvent::SwitchTab(next) => return Ok(Some(next)),
            PageEvent::Quit => return Ok(None),
        };

        if let Some(setting) = settings::SETTINGS.get(choice) {
            let current = fields.get(setting.status_field).to_string();
            if quick {
                if setting.key == "popup.font" {
                    let installed = pliers_popup::list_chinese_fonts();
                    let cycle = quick_font_cycle_values(&installed);
                    let next = cycle
                        .iter()
                        .position(|v| v.eq_ignore_ascii_case(current.trim()))
                        .map_or(0, |i| (i + 1) % cycle.len());
                    let next_val = if cycle[next].is_empty() {
                        "auto"
                    } else {
                        cycle[next].as_str()
                    };
                    feedback = Some(apply_feedback(target, setting.key, next_val, &mut fields));
                    continue;
                }
                feedback = match setting.kind {
                    ValueKind::Choice(allowed) if !allowed.is_empty() => {
                        let next = allowed
                            .iter()
                            .position(|v| *v == current)
                            .map_or(0, |i| (i + 1) % allowed.len());
                        Some(apply_feedback(
                            target,
                            setting.key,
                            allowed[next],
                            &mut fields,
                        ))
                    }
                    _ => Some(Feedback::info(format!(
                        "{} 是自由文本项，请按 Enter 打开输入框修改",
                        setting.label
                    ))),
                };
                continue;
            }

            let Some(value) = edit_setting_in_session(session, target, setting, &current)? else {
                continue;
            };
            let send_val = if setting.key == "popup.font" && value.trim().is_empty() {
                "auto"
            } else {
                value.as_str()
            };
            feedback = if value == current {
                Some(Feedback::info(format!(
                    "没改：{} 仍是 {}",
                    setting.key,
                    setting.display_value(&current)
                )))
            } else {
                Some(apply_feedback(target, setting.key, send_val, &mut fields))
            };
            continue;
        }

        if let Some((cmd, ..)) = ACTIONS.get(choice - settings::SETTINGS.len()) {
            feedback = match *cmd {
                "reload" => Some(apply_feedback(target, "reload", "", &mut fields)),
                "status" => match load_fields(target) {
                    Ok(fresh) => {
                        fields = fresh;
                        Some(Feedback::ok(format!(
                            "已刷新：{}",
                            client::status_summary(&fields)
                        )))
                    }
                    Err(e) => Some(Feedback::err(e.to_string())),
                },
                _ => None,
            };
        }
    }
}

/// 在全屏 TUI 中应用修改并返回状态栏反馈，不直接 println 破坏屏幕
pub(super) fn apply_feedback(
    target: Target,
    key: &str,
    value: &str,
    fields: &mut Fields,
) -> Feedback {
    match target {
        Target::Runtime => {
            if key == "reload" {
                return match client::ask("reload") {
                    Ok(Reply::Done(payload)) => {
                        *fields = Fields::parse(&payload);
                        Feedback::ok(format!("已重载：{}", client::status_summary(fields)))
                    }
                    Ok(Reply::Failed(msg)) => Feedback::err(format!("没成功：{msg}")),
                    Err(e) => Feedback::err(e),
                };
            }
            match client::ask(&format!("set {key} {value}")) {
                Ok(Reply::Done(payload)) => {
                    let fresh = Fields::parse(&payload);
                    let changed = fresh.get("changed").to_string();
                    *fields = fresh;
                    if changed.is_empty() {
                        Feedback::ok(format!("改好了：{key} = {value}"))
                    } else {
                        Feedback::ok(format!("改好了：{changed}"))
                    }
                }
                Ok(Reply::Failed(msg)) => Feedback::err(format!("没改成：{msg}")),
                Err(e) => Feedback::err(e),
            }
        }
        Target::File if key == "reload" => {
            let _ = client::ask("reload");
            match load_fields(Target::File) {
                Ok(fresh) => {
                    *fields = fresh;
                    Feedback::ok("已重新读取配置")
                }
                Err(e) => Feedback::err(e.to_string()),
            }
        }
        Target::File => {
            let path = pliers_engine::config::config_path();
            if pliers_engine::config::config_is_read_only(&path) {
                return match client::ask(&format!("set {key} {value}")) {
                    Ok(Reply::Done(payload)) => {
                        let fresh = Fields::parse(&payload);
                        let changed = fresh.get("changed").to_string();
                        *fields = fresh;
                        if changed.is_empty() {
                            Feedback::ok(format!("已改内存（只读未落盘）：{key} = {value}"))
                        } else {
                            Feedback::ok(format!("已改内存（只读未落盘）：{changed}"))
                        }
                    }
                    Ok(Reply::Failed(msg)) => Feedback::err(format!("没改成：{msg}")),
                    Err(_) => Feedback::err(format!(
                        "{} 为只读文件，且没有运行中的实例可改内存",
                        path.display()
                    )),
                };
            }
            match pliers_engine::config::write_setting(&path, key, value) {
                Ok(()) => {
                    let reloaded = matches!(client::ask("reload"), Ok(Reply::Done(_)));
                    if let Ok(cfg) = read_config() {
                        *fields = client::fields_from_config(&cfg);
                    }
                    let suffix = if reloaded { "（已热重载）" } else { "" };
                    Feedback::ok(format!("已写入：{key} = {value}{suffix}"))
                }
                Err(e) => Feedback::err(format!("没写成：{e}")),
            }
        }
    }
}
