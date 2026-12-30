//! `pliers dict`：本地分类词库与词包管理器（统一全屏交互页 + 子命令）。

use std::path::PathBuf;

use pliers_engine::Config;
use pliers_engine::packs::{
    CATALOG, DISABLED_SENTINEL, PackKind, active_pack_paths, count_entries, installed_packs,
    pack_path,
};
use serde_json::json;

use crate::cli::{DictArgs, DictSub};
use crate::{client, dict, ui};

mod install;
mod manage;
mod ops;

use install::install_cmd;
pub use install::install_pack_for_init;
pub(crate) use manage::run_in_session;
use manage::{display_id, manage_cmd};
use ops::{import_cmd, remove_cmd, toggle_enabled, update_cmd};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const BASE_SUB_PACKS: &[&str] = &["cn-ext", "cn-tencent", "cn-others"];

pub fn command(args: &DictArgs) -> Result<()> {
    match &args.command {
        None => {
            if args.json {
                list(true)
            } else if ui::is_interactive() {
                manage_cmd(false, None)
            } else {
                list(false)
            }
        }
        Some(DictSub::Manage { offline, mirror }) => manage_cmd(*offline, mirror.as_deref()),
        Some(DictSub::List { json }) => list(*json),
        Some(DictSub::Install {
            packs,
            force,
            offline,
            mirror,
            url,
        }) => install_cmd(packs, *force, *offline, mirror.as_deref(), url.as_deref()),
        Some(DictSub::Update {
            packs,
            force,
            mirror,
        }) => update_cmd(packs, *force, mirror.as_deref()),
        Some(DictSub::Enable { packs }) => toggle_enabled(packs, true),
        Some(DictSub::Disable { packs }) => toggle_enabled(packs, false),
        Some(DictSub::Remove { packs, yes }) => remove_cmd(packs, *yes),
        Some(DictSub::Import {
            files,
            kind,
            name,
            force,
        }) => import_cmd(files, kind, name.as_deref(), *force),
        Some(DictSub::Build {
            kind,
            file,
            refresh,
            scheme,
        }) => dict::build_command(*kind, file.clone(), *refresh, scheme.as_deref()),
        Some(DictSub::Dir) => {
            let config = Config::load()?;
            println!("{}", config.packs_dir().display());
            Ok(())
        }
    }
}

struct PackRow {
    id: String,
    kind: PackKind,
    official: bool,
    title: String,
    desc: String,
    installed: bool,
    enabled: bool,
    entries: usize,
    size_bytes: u64,
    path: PathBuf,
}

fn collect_rows(config: &Config) -> Vec<PackRow> {
    let packs_dir = config.packs_dir();
    let active_cn: Vec<PathBuf> = config.active_pinyin_packs();
    let active_en: Vec<PathBuf> = config.active_english_packs();

    let mut rows = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    for spec in CATALOG {
        seen_ids.insert((spec.kind, spec.id.to_string()));
        let path = pack_path(&packs_dir, spec.kind, spec.id);
        let installed = path.is_file();
        let enabled = installed
            && match spec.kind {
                PackKind::Pinyin => active_cn.contains(&path),
                PackKind::English => active_en.contains(&path),
            };
        let entries = if installed {
            count_entries(spec.kind, &path)
        } else {
            0
        };
        let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        rows.push(PackRow {
            id: spec.id.to_string(),
            kind: spec.kind,
            official: true,
            title: spec.title.to_string(),
            desc: format!("{}（{}）", spec.desc, spec.size_hint),
            installed,
            enabled,
            entries,
            size_bytes,
            path,
        });
    }

    for kind in [PackKind::Pinyin, PackKind::English] {
        for (id, path) in installed_packs(&packs_dir, kind) {
            if !seen_ids.insert((kind, id.clone())) {
                continue;
            }
            let enabled = match kind {
                PackKind::Pinyin => active_cn.contains(&path),
                PackKind::English => active_en.contains(&path),
            };
            let entries = count_entries(kind, &path);
            let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            rows.push(PackRow {
                id,
                kind,
                official: false,
                title: "本地自定义词包".into(),
                desc: path.display().to_string(),
                installed: true,
                enabled,
                entries,
                size_bytes,
                path,
            });
        }
    }
    rows
}

fn list(as_json: bool) -> Result<()> {
    let config = load_config()?;
    let rows = collect_rows(&config);

    if as_json {
        let items: Vec<_> = rows
            .iter()
            .map(|r| {
                json!({
                    "id": r.id,
                    "kind": r.kind.as_str(),
                    "official": r.official,
                    "title": r.title,
                    "installed": r.installed,
                    "enabled": r.enabled,
                    "entries": r.entries,
                    "size_bytes": r.size_bytes,
                    "path": r.path.display().to_string(),
                })
            })
            .collect();
        let out = json!({
            "packs_dir": config.packs_dir().display().to_string(),
            "pinyin_db": config.dict_path().display().to_string(),
            "pinyin_db_exists": config.dict_path().is_file(),
            "english_db": config.english_path().display().to_string(),
            "english_db_exists": config.english_path().is_file(),
            "packs": items,
        });
        println!("{}", serde_json::to_string(&out)?);
        return Ok(());
    }

    let base_files: Vec<(&str, PathBuf, &str)> = [
        ("english.db", config.english_path(), "通用英语主词表"),
        ("pinyin.db", config.dict_path(), "全量拼音整库（可选）"),
        ("wubi.db", config.wubi_path(), "五笔 / 码表库"),
    ]
    .into_iter()
    .filter(|(label, path, _)| *label == "english.db" || path.is_file())
    .collect();
    if !base_files.is_empty() {
        println!("{}", ui::heading("基础词库文件"));
        for (label, path, desc) in base_files {
            let state = if path.is_file() {
                format!(
                    "{} {}",
                    ui::good("已安装"),
                    ui::size(&path).unwrap_or_default()
                )
            } else {
                ui::dim("未安装")
            };
            println!(
                "  {}  {}  {}",
                ui::bold(ui::pad(label, 14)),
                ui::pad(&state, 18),
                ui::dim(desc)
            );
        }
    }

    for (kind, heading) in [
        (PackKind::Pinyin, "中文分类词包（packs/pinyin/）"),
        (PackKind::English, "英文分类词包（packs/english/）"),
    ] {
        println!();
        println!("{}", ui::heading(heading));
        for row in rows.iter().filter(|r| r.kind == kind) {
            let badge = if row.enabled {
                ui::good("● 已启用")
            } else if row.installed {
                ui::warn("○ 已停用")
            } else {
                ui::dim("· 未安装")
            };
            let stats = if row.installed {
                format!("{} 词 / {}", row.entries, ui::human_size(row.size_bytes))
            } else {
                String::new()
            };
            let tag = if row.official { "" } else { " [自定义]" };
            println!(
                "  {}  {}  {}{}",
                ui::command(ui::pad(&display_id(&row.id), 14)),
                ui::pad(&badge, 12),
                row.title,
                ui::dim(tag)
            );
            if !stats.is_empty() {
                println!("      {}  {}", ui::dim(&stats), ui::dim(&row.desc));
            } else {
                println!("      {}", ui::dim(&row.desc));
            }
        }
    }

    println!();
    println!(
        "{}",
        ui::dim(
            "常用：pliers dict（全屏管理）| install <包名> | update | enable/disable <包名> | remove <包名> | import <文件> --kind pinyin|english"
        )
    );
    Ok(())
}

fn persist_enabled_exact(
    config: &mut Config,
    kind: PackKind,
    enabled: &[String],
    quiet: bool,
) -> Result<bool> {
    let packs_dir = config.packs_dir();
    let mut next: Vec<String> = enabled
        .iter()
        .filter(|id| !id.eq_ignore_ascii_case(DISABLED_SENTINEL))
        .cloned()
        .collect();
    if next.is_empty() && !installed_packs(&packs_dir, kind).is_empty() {
        next.push(DISABLED_SENTINEL.to_string());
    }
    write_pack_list_setting(config, kind, next, quiet)
}

fn persist_enabled_additions(
    config: &mut Config,
    kind: PackKind,
    additions: &[String],
    quiet: bool,
) -> Result<bool> {
    if additions.is_empty() {
        return Ok(false);
    }
    let packs_dir = config.packs_dir();
    let current = match kind {
        PackKind::Pinyin => &config.dict.packs,
        PackKind::English => &config.english.packs,
    };
    let mut next: Vec<String> = if current.is_empty() {
        installed_packs(&packs_dir, kind)
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    } else {
        current
            .iter()
            .filter(|id| !id.eq_ignore_ascii_case(DISABLED_SENTINEL))
            .cloned()
            .collect()
    };
    for id in additions {
        if !next.iter().any(|old| old == id) {
            next.push(id.clone());
        }
    }
    persist_enabled_exact(config, kind, &next, quiet)
}

fn persist_enabled_removals(
    config: &mut Config,
    kind: PackKind,
    removals: &[String],
    quiet: bool,
) -> Result<bool> {
    if removals.is_empty() {
        return Ok(false);
    }
    let packs_dir = config.packs_dir();
    let current = match kind {
        PackKind::Pinyin => &config.dict.packs,
        PackKind::English => &config.english.packs,
    };
    let mut next: Vec<String> = if current.is_empty() {
        active_pack_paths(&packs_dir, kind, &[])
            .into_iter()
            .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_string))
            .collect()
    } else {
        current
            .iter()
            .filter(|id| !id.eq_ignore_ascii_case(DISABLED_SENTINEL))
            .cloned()
            .collect()
    };
    next.retain(|id| !removals.iter().any(|r| r == id));
    persist_enabled_exact(config, kind, &next, quiet)
}

fn write_pack_list_setting(
    config: &mut Config,
    kind: PackKind,
    list: Vec<String>,
    quiet: bool,
) -> Result<bool> {
    let key = match kind {
        PackKind::Pinyin => "dict.packs",
        PackKind::English => "english.packs",
    };
    match kind {
        PackKind::Pinyin => config.dict.packs = list.clone(),
        PackKind::English => config.english.packs = list.clone(),
    }
    let cfg_path = pliers_engine::config::config_path();
    let csv = list.join(",");
    if pliers_engine::config::config_is_read_only(&cfg_path) {
        let live_applied = if csv.is_empty() {
            false
        } else {
            match client::ask(&format!("set {key} {csv}")) {
                Ok(client::Reply::Done(_)) => {
                    if !quiet {
                        println!("{} 已实时热重载词库（无需重启输入法）", ui::good("✓"));
                    }
                    true
                }
                Ok(client::Reply::Failed(err)) => {
                    if !quiet {
                        println!("{} 实时热重载失败：{err}", ui::warn("!"));
                    }
                    false
                }
                Err(_) => {
                    if !quiet {
                        println!(
                            "{}",
                            ui::dim("（当前未检测到运行中的输入法，下次启动生效）")
                        );
                    }
                    false
                }
            }
        };
        if !quiet {
            println!(
                "{} {} 为只读配置（Nix/Hjem 管理）；如需重启后保留精确勾选，请在 Nix 配置中设置 `{key} = {:?}`（不写 `{key}` 时自动加载目录内全部已装词包）",
                ui::warn("!"),
                cfg_path.display(),
                list
            );
        }
        return Ok(live_applied);
    }
    if !cfg_path.exists() {
        crate::config_cmd::write_template(false)?;
    }
    pliers_engine::config::write_setting(&cfg_path, key, &csv)?;
    Ok(false)
}

fn reload_running_if_any(quiet: bool) {
    match client::ask("reload") {
        Ok(client::Reply::Done(_)) => {
            if !quiet {
                println!(
                    "{} 已通知运行中的输入法热重载词库（立即生效）",
                    ui::good("✓")
                );
            }
        }
        Ok(client::Reply::Failed(err)) => {
            if !quiet {
                println!("{} 自动热重载失败：{err}", ui::warn("!"));
            }
        }
        Err(_) => {
            if !quiet {
                println!(
                    "{}",
                    ui::dim("（当前未检测到运行中的输入法，下次启动生效）")
                );
            }
        }
    }
}

fn load_config() -> Result<Config> {
    let mut config = Config::load()?;
    let cfg_path = pliers_engine::config::config_path();
    if pliers_engine::config::config_is_read_only(&cfg_path)
        && let Ok(client::Reply::Done(payload)) = client::ask("status")
    {
        let fields = client::Fields::parse(&payload);
        if fields.get("packs_reported") == "true" {
            let split = |s: &str| -> Vec<String> {
                s.split(',')
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(str::to_string)
                    .collect()
            };
            config.dict.packs = split(fields.get("dict_packs"));
            config.english.packs = split(fields.get("english_packs"));
        }
    }
    Ok(config)
}
