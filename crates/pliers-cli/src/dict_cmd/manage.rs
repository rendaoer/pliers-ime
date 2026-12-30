//! `pliers dict` 全屏交互式词包管理面板。

use pliers_engine::packs::{PackKind, find_spec};

use super::install::install_cmd;
use super::ops::{remove_quiet, toggle_enabled_quiet, update_cmd};
use super::{BASE_SUB_PACKS, PackRow, Result, collect_rows, load_config};
use crate::tui::{DetailLine, Feedback, Hotkey, ListEntry, ListPageSpec, PageEvent, Session, Tone};
use crate::ui;

pub(super) fn display_id(id: &str) -> String {
    match BASE_SUB_PACKS.iter().position(|s| *s == id) {
        Some(i) if i + 1 == BASE_SUB_PACKS.len() => format!("└ {id}"),
        Some(_) => format!("├ {id}"),
        None => id.to_string(),
    }
}

pub(super) fn role_tag(row: &PackRow) -> &'static str {
    match row.kind {
        PackKind::English => "[英文]",
        PackKind::Pinyin => {
            if find_spec(&row.id).is_some_and(|s| s.is_base) {
                "[主词库]"
            } else if BASE_SUB_PACKS.contains(&row.id.as_str()) {
                "[白霜扩展]"
            } else if row.official {
                "[扩展]"
            } else {
                "[自定义]"
            }
        }
    }
}

fn target_hint() -> &'static str {
    if pliers_engine::config::config_is_read_only(&pliers_engine::config::config_path()) {
        "只读配置 · 实时热同步到运行中实例"
    } else {
        "配置与词包目录自动同步并热重载"
    }
}

pub(super) fn manage_cmd(offline: bool, mirror: Option<&str>) -> Result<()> {
    if !ui::is_interactive() {
        return Err(
            "`pliers dict` 交互管理页需要在交互终端里运行（脚本请使用 `list / install / update / enable / disable / remove`）"
                .into(),
        );
    }
    crate::hub::run(
        crate::hub::HubTab::Dict,
        crate::config_cmd::Target::File,
        offline,
        mirror,
    )
}

pub(crate) fn run_in_session(
    session: &mut Session,
    cursor: &mut usize,
    offline: bool,
    mirror: Option<&str>,
) -> Result<crate::hub::TabOutcome> {
    let mut feedback: Option<Feedback> = None;

    let hotkeys = [
        Hotkey {
            key: ' ',
            label: "启停/下载",
            allow_all: false,
        },
        Hotkey {
            key: 'i',
            label: "下载",
            allow_all: true,
        },
        Hotkey {
            key: 'u',
            label: "更新",
            allow_all: true,
        },
        Hotkey {
            key: 'd',
            label: "删除",
            allow_all: true,
        },
    ];

    loop {
        let cfg = load_config()?;
        let rows = collect_rows(&cfg);
        let enabled_cnt = rows.iter().filter(|r| r.enabled).count();
        let installed_cnt = rows.iter().filter(|r| r.installed).count();
        let status = format!(
            "已启用 {enabled_cnt} · 已安装 {installed_cnt} · 共 {} 个词包（中文建议保留 1 个主词库）",
            rows.len()
        );

        let entries: Vec<ListEntry> = rows
            .iter()
            .map(|row| {
                let (badge, tone) = if row.enabled {
                    ("已启用".to_string(), Tone::Good)
                } else if row.installed {
                    ("已停用".to_string(), Tone::Warn)
                } else {
                    ("未安装".to_string(), Tone::Muted)
                };
                let role = role_tag(row);
                let size_or_hint = if row.installed {
                    format!("{} 词 · {}", row.entries, ui::human_size(row.size_bytes))
                } else {
                    find_spec(&row.id)
                        .map(|s| s.size_hint.to_string())
                        .unwrap_or_default()
                };
                let mut detail_lines = vec![
                    DetailLine::kv("词包 ID", &row.id, Tone::Accent),
                    DetailLine::kv(
                        "分类",
                        format!("{role} · {}", row.kind.label()),
                        Tone::Normal,
                    ),
                    DetailLine::kv("状态", &badge, tone),
                ];
                if !size_or_hint.is_empty() {
                    detail_lines.push(DetailLine::kv("规模", &size_or_hint, Tone::Normal));
                }
                detail_lines.push(DetailLine::kv(
                    "路径",
                    row.path.display().to_string(),
                    Tone::Muted,
                ));
                detail_lines.push(DetailLine::Blank);
                detail_lines.push(DetailLine::section("词包说明"));
                detail_lines.push(DetailLine::text(&row.desc));

                ListEntry {
                    label: display_id(&row.id),
                    badge,
                    badge_tone: tone,
                    summary: format!("{role} {}", row.title),
                    search_text: format!("{} {} {}", row.id, row.title, role),
                    active: row.enabled,
                    detail_title: format!("{}（{}）", row.title, row.id),
                    detail_lines,
                }
            })
            .collect();

        let spec = ListPageSpec {
            title: "词包管理",
            subtitle: target_hint(),
            status_line: &status,
            list_title: "词包列表",
            detail_panel_title: "词包详情",
            feedback: feedback.as_ref(),
            entries: &entries,
            hotkeys: &hotkeys,
            searchable: true,
            checkbox_style: true,
            enter_label: Some("启停/下载"),
            tabs: Some((crate::hub::TAB_LABELS, crate::hub::HubTab::Dict.index())),
        };

        let (key, all, idx) = match session.run_list_page(&spec, cursor)? {
            PageEvent::Select(i) => (' ', false, i),
            PageEvent::Hotkey { key, all, index } => (key, all, index),
            PageEvent::SwitchTab(next) => return Ok(Some(next)),
            PageEvent::Quit => return Ok(None),
        };
        *cursor = idx;

        let applicable = |r: &PackRow| match key {
            'i' => !r.installed && find_spec(&r.id).is_some(),
            ' ' => true,
            'u' => r.installed && find_spec(&r.id).is_some(),
            _ => r.installed,
        };
        let ids: Vec<String> = if all {
            rows.iter()
                .filter(|r| applicable(r))
                .map(|r| r.id.clone())
                .collect()
        } else {
            rows.get(idx)
                .filter(|r| applicable(r))
                .map(|r| vec![r.id.clone()])
                .unwrap_or_default()
        };
        if ids.is_empty() {
            let verb = match key {
                'i' => "下载",
                ' ' => "切换",
                'u' => "更新",
                _ => "删除",
            };
            feedback = Some(Feedback::warn(format!("没有可{verb}的词包")));
            continue;
        }

        match key {
            ' ' if rows[idx].installed => {
                let enable = !rows[idx].enabled;
                feedback = Some(match toggle_enabled_quiet(&ids, enable) {
                    Ok(msg) => Feedback::ok(msg),
                    Err(e) => Feedback::err(e.to_string()),
                });
            }
            ' ' | 'i' => {
                let res =
                    session.suspend(true, || install_cmd(&ids, false, offline, mirror, None))?;
                feedback = Some(match res {
                    Ok(()) => Feedback::ok(format!("已下载并启用：{}", ids.join(", "))),
                    Err(e) => Feedback::err(e.to_string()),
                });
            }
            'u' => {
                let res = session.suspend(true, || update_cmd(&ids, false, mirror))?;
                feedback = Some(match res {
                    Ok(()) => Feedback::ok(format!("已完成更新检查：{}", ids.join(", "))),
                    Err(e) => Feedback::err(e.to_string()),
                });
            }
            'd' => {
                let msg = format!(
                    "确认删除本地词包 [{}]？\n删除后将从启用列表移出并释放磁盘空间。",
                    ids.join(", ")
                );
                if session.confirm_modal("确认删除词包", &msg, true, false)? {
                    feedback = Some(match remove_quiet(&ids) {
                        Ok(done) => Feedback::ok(done),
                        Err(e) => Feedback::err(e.to_string()),
                    });
                } else {
                    feedback = Some(Feedback::info("已取消删除"));
                }
            }
            _ => {}
        }
    }
}
