//! `pliers user`：用户个人学习数据（`user.db`）的查看、裁剪与隐私清理。

use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;

use pliers_engine::Config;
use pliers_engine::dict::{
    ClearScope, UserBackup, clear_user_data_at, export_user_data_at, import_user_data_at,
    prune_user_data_at, user_stats_at,
};
use serde_json::json;

use crate::cli::{UserArgs, UserSub};
use crate::tui::{DetailLine, Feedback, ListEntry, ListPageSpec, PageEvent, Session, Tone};
use crate::{client, ui};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn command(args: &UserArgs) -> Result<()> {
    match &args.command {
        None if args.json => stats(true),
        None if ui::is_interactive() => interactive(),
        None => stats(false),
        Some(UserSub::Stats { json }) => stats(*json),
        Some(UserSub::Prune) => prune(),
        Some(UserSub::Clear { scope, yes }) => clear(scope, *yes),
        Some(UserSub::Export { file }) => export(file.as_deref()),
        Some(UserSub::Import { file, replace }) => import(file, *replace),
    }
}

fn stats(as_json: bool) -> Result<()> {
    let config = Config::load()?;
    let path = config.user_path();
    let st = user_stats_at(&path)?;
    let mode_str = file_mode_octal(&path);

    if as_json {
        let out = json!({
            "path": path.display().to_string(),
            "exists": path.exists(),
            "mode": mode_str,
            "learn": config.engine.learn,
            "file_bytes": st.file_bytes,
            "words": st.words,
            "phrases": st.phrases,
            "bigrams": st.bigrams,
            "hidden": st.hidden,
        });
        println!("{}", serde_json::to_string(&out)?);
        return Ok(());
    }

    println!("{}", ui::heading("用户学习数据（user.db）"));
    println!("  路径        {}", path.display());
    println!(
        "  文件        {}",
        if path.exists() {
            format!("{}（权限 {mode_str}）", ui::human_size(st.file_bytes))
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
    println!("  个人词频    {} 条（user_word）", st.words);
    println!("  相邻搭配    {} 条（user_bigram）", st.bigrams);
    println!("  自造词句    {} 条（user_phrase）", st.phrases);
    println!("  屏蔽名单    {} 条（user_hidden）", st.hidden);
    if !ui::is_interactive() {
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
        println!(
            "  {}  导出/合并备份个人词频",
            ui::command("pliers user export backup.json / pliers user import backup.json")
        );
    }
    Ok(())
}

fn interactive() -> Result<()> {
    crate::hub::run(
        crate::hub::HubTab::User,
        crate::config_cmd::Target::File,
        false,
        None,
    )
}

pub(crate) fn run_in_session(
    session: &mut Session,
    cursor: &mut usize,
) -> Result<crate::hub::TabOutcome> {
    let mut feedback: Option<Feedback> = None;

    loop {
        let config = Config::load()?;
        let path = config.user_path();
        let st = user_stats_at(&path)?;
        let mode_str = file_mode_octal(&path);

        let file_desc = if path.exists() {
            format!("{} · 权限 {mode_str}", ui::human_size(st.file_bytes))
        } else {
            "尚未创建".to_string()
        };
        let learn_desc = if config.engine.learn {
            "学习开启（无痕/密码框自动暂停）"
        } else {
            "隐私模式（已暂停写入）"
        };
        let subtitle = format!("{}  ·  {file_desc}", path.display());
        let status = format!(
            "{learn_desc}  |  词频 {} · 搭配 {} · 自造词句 {} · 屏蔽 {}",
            st.words, st.bigrams, st.phrases, st.hidden
        );

        let entries = vec![
            ListEntry {
                label: "裁剪陈旧记录".into(),
                badge: "安全维护".into(),
                badge_tone: Tone::Good,
                summary: "淘汰 90 天以上一次性记录并 VACUUM".into(),
                search_text: "prune".into(),
                active: false,
                detail_title: "裁剪陈旧记录（prune）".into(),
                detail_lines: vec![
                    DetailLine::kv("影响范围", "陈旧一次性词频与超限搭配", Tone::Good),
                    DetailLine::kv(
                        "磁盘整理",
                        "执行 VACUUM 擦除空闲页并校准 0600 权限",
                        Tone::Normal,
                    ),
                    DetailLine::Blank,
                    DetailLine::text(
                        "保留你高频使用的常用词与短语，仅淘汰 90 天以上只出现过一次的偶发记录。",
                    ),
                ],
            },
            ListEntry {
                label: "导出备份（JSON）".into(),
                badge: "跨设备同步".into(),
                badge_tone: Tone::Good,
                summary: "将词频/自造句/搭配/屏蔽名单导出为 JSON（0600 权限）".into(),
                search_text: "export backup".into(),
                active: false,
                detail_title: "导出个人学习数据备份（export）".into(),
                detail_lines: vec![
                    DetailLine::kv(
                        "导出内容",
                        "词频、按码词频、自造句、搭配、屏蔽名单",
                        Tone::Good,
                    ),
                    DetailLine::kv(
                        "文件权限",
                        "自动收紧为 0600（仅当前用户可读）",
                        Tone::Normal,
                    ),
                    DetailLine::Blank,
                    DetailLine::text(
                        "导出为纯文本 JSON，便于跨设备迁移或在重装系统前备份你的输入习惯。",
                    ),
                ],
            },
            ListEntry {
                label: "合并导入备份".into(),
                badge: "无损合并".into(),
                badge_tone: Tone::Accent,
                summary: "从 JSON 备份导入，次数累加、时间取最新".into(),
                search_text: "import restore".into(),
                active: false,
                detail_title: "从 JSON 备份合并导入（import）".into(),
                detail_lines: vec![
                    DetailLine::kv(
                        "合并策略",
                        "相同条目累加次数，last_used 取最新时间戳",
                        Tone::Accent,
                    ),
                    DetailLine::kv("热生效", "导入完成后自动通知运行中的实例重载", Tone::Normal),
                    DetailLine::Blank,
                    DetailLine::text(
                        "不会覆盖现有习惯；如需彻底替换请使用命令行 `pliers user import <文件> --replace`。",
                    ),
                ],
            },
            ListEntry {
                label: "清空相邻搭配".into(),
                badge: format!("{} 条", st.bigrams),
                badge_tone: Tone::Warn,
                summary: "清理 user_bigram，保留常用词频".into(),
                search_text: "bigrams".into(),
                active: false,
                detail_title: "清空相邻词搭配（user_bigram）".into(),
                detail_lines: vec![
                    DetailLine::kv("当前记录", format!("{} 条", st.bigrams), Tone::Warn),
                    DetailLine::kv("影响表", "user_bigram", Tone::Muted),
                    DetailLine::Blank,
                    DetailLine::text(
                        "仅忘掉词与词之间的上下文联想搭配，个人常用词频与自造词句完全保留。",
                    ),
                ],
            },
            ListEntry {
                label: "清空个人词频".into(),
                badge: format!("{} 条", st.words),
                badge_tone: Tone::Warn,
                summary: "清理 user_word，排序恢复词库默认".into(),
                search_text: "words".into(),
                active: false,
                detail_title: "清空个人词频（user_word）".into(),
                detail_lines: vec![
                    DetailLine::kv("当前记录", format!("{} 条", st.words), Tone::Warn),
                    DetailLine::kv("影响表", "user_word", Tone::Muted),
                    DetailLine::Blank,
                    DetailLine::text("清空所有选词调频记录，候选排序恢复为词库原始权重。"),
                ],
            },
            ListEntry {
                label: "清空自造词句".into(),
                badge: format!("{} 条", st.phrases),
                badge_tone: Tone::Warn,
                summary: "清理 user_phrase，删掉自己拼出的新词".into(),
                search_text: "phrases".into(),
                active: false,
                detail_title: "清空自造词句（user_phrase）".into(),
                detail_lines: vec![
                    DetailLine::kv("当前记录", format!("{} 条", st.phrases), Tone::Warn),
                    DetailLine::kv("影响表", "user_phrase", Tone::Muted),
                    DetailLine::Blank,
                    DetailLine::text("删除你连续选词拼接而被记住的自定义短句与新词。"),
                ],
            },
            ListEntry {
                label: "清空屏蔽名单".into(),
                badge: format!("{} 条", st.hidden),
                badge_tone: Tone::Warn,
                summary: "清理 user_hidden，恢复被隐藏的候选".into(),
                search_text: "hidden".into(),
                active: false,
                detail_title: "清空屏蔽名单（user_hidden）".into(),
                detail_lines: vec![
                    DetailLine::kv("当前记录", format!("{} 条", st.hidden), Tone::Warn),
                    DetailLine::kv("影响表", "user_hidden", Tone::Muted),
                    DetailLine::Blank,
                    DetailLine::text("恢复此前被加入屏蔽名单的候选项。"),
                ],
            },
            ListEntry {
                label: "全部清空".into(),
                badge: format!("共 {} 条", st.words + st.bigrams + st.phrases + st.hidden),
                badge_tone: Tone::Bad,
                summary: "删除全部学习记录并 VACUUM 擦除磁盘页".into(),
                search_text: "all clear".into(),
                active: false,
                detail_title: "清空全部学习记录（不可恢复）".into(),
                detail_lines: vec![
                    DetailLine::kv(
                        "将清除",
                        format!(
                            "词频 {} + 搭配 {} + 自造词 {} + 屏蔽 {}",
                            st.words, st.bigrams, st.phrases, st.hidden
                        ),
                        Tone::Bad,
                    ),
                    DetailLine::kv("磁盘擦除", "立即执行 VACUUM 清除残留数据页", Tone::Normal),
                    DetailLine::Blank,
                    DetailLine::text("彻底抹除 user.db 中所有个人输入学习痕迹，不影响系统词库。"),
                ],
            },
        ];

        let spec = ListPageSpec {
            title: "用户学习数据管理（user.db）",
            subtitle: &subtitle,
            status_line: &status,
            list_title: "可用维护操作",
            detail_panel_title: "操作影响说明",
            feedback: feedback.as_ref(),
            entries: &entries,
            hotkeys: &[],
            searchable: false,
            checkbox_style: false,
            enter_label: Some("执行"),
            tabs: Some((crate::hub::TAB_LABELS, crate::hub::HubTab::User.index())),
        };

        let choice = match session.run_list_page(&spec, cursor)? {
            PageEvent::Select(i) => i,
            PageEvent::Hotkey { .. } => continue,
            PageEvent::SwitchTab(next) => return Ok(Some(next)),
            PageEvent::Quit => return Ok(None),
        };
        *cursor = choice;

        if choice == 0 {
            if !path.exists() {
                feedback = Some(Feedback::info("尚无用户数据文件"));
            } else {
                let removed = prune_user_data_at(&path)?;
                reload_running_if_any();
                feedback = Some(Feedback::ok(format!(
                    "已淘汰 {removed} 条陈旧/超限记录，并完成 VACUUM 擦除"
                )));
            }
            continue;
        }
        if choice == 1 {
            let Some(dest_str) = session.input_page(
                "导出用户学习数据",
                "JSON 备份（自动设 0600 权限）",
                "目标备份文件路径",
                "输入保存路径（支持 ~ 展开），确认后立即写出当前全部个人学习数据",
                "~/pliers-user-backup.json",
            )?
            else {
                continue;
            };
            let trimmed = dest_str.trim();
            if trimmed.is_empty() {
                feedback = Some(Feedback::warn("未输入导出路径"));
                continue;
            }
            let dest = pliers_engine::config::expand(trimmed);
            feedback = Some(match export_to_file(&path, &dest) {
                Ok(total) => Feedback::ok(format!("已导出 {total} 条记录到 {}", dest.display())),
                Err(e) => Feedback::err(format!("导出失败：{e}")),
            });
            continue;
        }
        if choice == 2 {
            let Some(src_str) = session.input_page(
                "合并导入用户学习数据",
                "相同条目累加次数 · 自动热重载",
                "备份 JSON 文件路径",
                "输入之前导出的 JSON 备份路径（支持 ~ 展开）",
                "~/pliers-user-backup.json",
            )?
            else {
                continue;
            };
            let trimmed = src_str.trim();
            if trimmed.is_empty() {
                feedback = Some(Feedback::warn("未输入导入路径"));
                continue;
            }
            let src = pliers_engine::config::expand(trimmed);
            feedback = Some(match import_from_file(&path, &src, false) {
                Ok(report) => Feedback::ok(format!(
                    "已合并导入 {} 条记录（词频 {} · 自造句 {} · 搭配 {}）",
                    report.total(),
                    report.words + report.code_words,
                    report.phrases,
                    report.bigrams
                )),
                Err(e) => Feedback::err(format!("导入失败：{e}")),
            });
            continue;
        }

        let scope = match choice {
            3 => ClearScope::Bigrams,
            4 => ClearScope::Words,
            5 => ClearScope::Phrases,
            6 => ClearScope::Hidden,
            _ => ClearScope::All,
        };
        let label = scope_label(scope);
        let msg =
            format!("即将清空「{label}」并执行 VACUUM 擦除磁盘页。\n此操作不可恢复，确定继续吗？");
        if session.confirm_modal("确认清理隐私数据", &msg, true, false)? {
            if !path.exists() {
                feedback = Some(Feedback::info("尚无用户数据文件"));
            } else {
                let removed = clear_user_data_at(&path, scope)?;
                reload_running_if_any();
                feedback = Some(Feedback::ok(format!(
                    "已清理「{label}」共 {removed} 条记录，并完成 VACUUM 擦除"
                )));
            }
        } else {
            feedback = Some(Feedback::info(format!("已取消清理「{label}」")));
        }
    }
}

fn prune() -> Result<()> {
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

fn clear(scope_name: &str, yes: bool) -> Result<()> {
    let scope = parse_scope(scope_name)?;
    let config = Config::load()?;
    let path = config.user_path();
    if !path.exists() {
        println!("{} 尚无用户数据文件：{}", ui::dim("·"), path.display());
        return Ok(());
    }

    if !yes {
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

fn export_to_file(user_path: &Path, dest: &Path) -> Result<usize> {
    let backup = export_user_data_at(user_path)?;
    let json = serde_json::to_string_pretty(&backup)?;
    if let Some(dir) = dest.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(dest, format!("{json}\n"))?;
    pliers_engine::dict::restrict_private_permissions(dest);
    Ok(backup.words.len()
        + backup.code_words.len()
        + backup.phrases.len()
        + backup.bigrams.len()
        + backup.hidden.len())
}

fn import_from_file(
    user_path: &Path,
    src: &Path,
    replace: bool,
) -> Result<pliers_engine::dict::UserImportReport> {
    let raw = std::fs::read_to_string(src)
        .map_err(|e| format!("读不了备份文件 {}：{e}", src.display()))?;
    let backup: UserBackup =
        serde_json::from_str(&raw).map_err(|e| format!("备份 JSON 格式有误：{e}"))?;
    let report = import_user_data_at(user_path, &backup, replace)?;
    reload_running_if_any();
    Ok(report)
}

fn export(dest: Option<&Path>) -> Result<()> {
    let config = Config::load()?;
    let path = config.user_path();
    let backup = export_user_data_at(&path)?;
    let json = serde_json::to_string_pretty(&backup)?;
    match dest {
        Some(file) if file.as_os_str() != "-" => {
            if let Some(dir) = file.parent()
                && !dir.as_os_str().is_empty()
            {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(file, format!("{json}\n"))?;
            pliers_engine::dict::restrict_private_permissions(file);
            let total = backup.words.len()
                + backup.code_words.len()
                + backup.phrases.len()
                + backup.bigrams.len()
                + backup.hidden.len();
            println!(
                "{} 已导出 {total} 条个人学习数据到 {}（词频 {} · 按码词频 {} · 自造句 {} · 搭配 {} · 屏蔽 {}，权限 0600）",
                ui::good("✓"),
                file.display(),
                backup.words.len(),
                backup.code_words.len(),
                backup.phrases.len(),
                backup.bigrams.len(),
                backup.hidden.len(),
            );
        }
        _ => {
            println!("{json}");
        }
    }
    Ok(())
}

fn import(src: &Path, replace: bool) -> Result<()> {
    let raw = if src.as_os_str() == "-" {
        let mut buf = String::new();
        io::stdin().read_to_string(&mut buf)?;
        buf
    } else {
        std::fs::read_to_string(src)
            .map_err(|e| format!("读不了备份文件 {}：{e}", src.display()))?
    };
    let backup: UserBackup =
        serde_json::from_str(&raw).map_err(|e| format!("备份 JSON 格式有误：{e}"))?;
    let config = Config::load()?;
    let user_path = config.user_path();
    let report = import_user_data_at(&user_path, &backup, replace)?;
    reload_running_if_any();
    let mode_label = if replace {
        "覆盖导入"
    } else {
        "合并导入"
    };
    println!(
        "{} 已{mode_label} {} 条记录到 {}（词频 {} · 按码词频 {} · 自造句 {} · 搭配 {} · 屏蔽 {}）",
        ui::good("✓"),
        report.total(),
        user_path.display(),
        report.words,
        report.code_words,
        report.phrases,
        report.bigrams,
        report.hidden,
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
