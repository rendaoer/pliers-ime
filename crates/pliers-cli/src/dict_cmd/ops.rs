//! 词包启停、删除、本地导入与增量更新命令。

use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use pliers_engine::Config;
use pliers_engine::packs::{
    CATALOG, PackKind, PackSource, PackSpec, count_entries, find_spec, import_english_pack,
    import_pinyin_pack, pack_path, release_url, validate_id,
};

use super::install::{expand_install_targets, install_pack_spec};
use super::manage::{display_id, role_tag};
use super::{
    PackRow, Result, collect_rows, load_config, persist_enabled_additions,
    persist_enabled_removals, reload_running_if_any,
};
use crate::tui::{self, DetailLine, ListEntry, Tone};
use crate::{english, fetch, ui};

fn find_installed_kind(packs_dir: &Path, id: &str) -> Result<PackKind> {
    if let Some(spec) = find_spec(id) {
        return Ok(spec.kind);
    }
    let has_cn = pack_path(packs_dir, PackKind::Pinyin, id).is_file();
    let has_en = pack_path(packs_dir, PackKind::English, id).is_file();
    match (has_cn, has_en) {
        (true, false) => Ok(PackKind::Pinyin),
        (false, true) => Ok(PackKind::English),
        (true, true) => Err(format!("中文与英文目录都存在同名词包 {id:?}").into()),
        (false, false) => {
            Err(format!("本地找不到词包 {id:?}（运行 `pliers dict list` 查看已有词包）").into())
        }
    }
}

pub(super) fn toggle_enabled(packs: &[String], enable: bool) -> Result<()> {
    let mut config = load_config()?;
    let target_ids: Vec<String> = if packs.is_empty() && ui::is_interactive() {
        let rows = collect_rows(&config);
        let pool: Vec<&PackRow> = rows
            .iter()
            .filter(|r| r.installed && r.enabled != enable)
            .collect();
        if pool.is_empty() {
            println!("没有可{}的本地词包。", if enable { "开启" } else { "关闭" });
            return Ok(());
        }
        let entries: Vec<ListEntry> = pool
            .iter()
            .map(|r| ListEntry {
                label: display_id(&r.id),
                badge: format!("{} 词", r.entries),
                badge_tone: Tone::Accent,
                summary: format!("{} {}", role_tag(r), r.title),
                search_text: format!("{} {}", r.id, r.title),
                active: false,
                detail_title: format!("{}（{}）", r.title, r.id),
                detail_lines: vec![
                    DetailLine::kv("词包", &r.id, Tone::Accent),
                    DetailLine::kv("规模", format!("{} 词", r.entries), Tone::Normal),
                    DetailLine::Blank,
                    DetailLine::text(&r.desc),
                ],
            })
            .collect();
        let title = if enable {
            "选择要启用的词包"
        } else {
            "选择要停用的词包（保留文件）"
        };
        let Some(indices) = tui::multi_select_once(
            title,
            if enable {
                "pliers dict enable"
            } else {
                "pliers dict disable"
            },
            &entries,
            &vec![false; pool.len()],
        )?
        else {
            return Err(ui::cancelled());
        };
        if indices.is_empty() {
            println!("没有勾选任何词包。");
            return Ok(());
        }
        indices.into_iter().map(|i| pool[i].id.clone()).collect()
    } else if packs.is_empty() {
        return Err(format!(
            "请指定要{}的词包名（运行 `pliers dict list` 查看）",
            if enable { "启用" } else { "停用" }
        )
        .into());
    } else {
        packs.to_vec()
    };

    let msg = toggle_enabled_inner(&mut config, &target_ids, enable, false)?;
    println!("{} {msg}", ui::good("✓"));
    Ok(())
}

pub(super) fn toggle_enabled_quiet(target_ids: &[String], enable: bool) -> Result<String> {
    let mut config = load_config()?;
    toggle_enabled_inner(&mut config, target_ids, enable, true)
}

fn toggle_enabled_inner(
    config: &mut Config,
    target_ids: &[String],
    enable: bool,
    quiet: bool,
) -> Result<String> {
    let packs_dir = config.packs_dir();
    let mut cn_targets = Vec::new();
    let mut en_targets = Vec::new();
    for id in target_ids {
        validate_id(id)?;
        let kind = find_installed_kind(&packs_dir, id)?;
        if enable && !pack_path(&packs_dir, kind, id).is_file() {
            return Err(format!("词包 {id:?} 尚未安装，先运行 `pliers dict install {id}`").into());
        }
        match kind {
            PackKind::Pinyin => cn_targets.push(id.clone()),
            PackKind::English => en_targets.push(id.clone()),
        }
    }

    let mut synced_via_set = false;
    if enable {
        synced_via_set |= persist_enabled_additions(config, PackKind::Pinyin, &cn_targets, quiet)?;
        synced_via_set |= persist_enabled_additions(config, PackKind::English, &en_targets, quiet)?;
    } else {
        synced_via_set |= persist_enabled_removals(config, PackKind::Pinyin, &cn_targets, quiet)?;
        synced_via_set |= persist_enabled_removals(config, PackKind::English, &en_targets, quiet)?;
    }
    if !synced_via_set {
        reload_running_if_any(quiet);
    }
    let suffix = if synced_via_set {
        "（已实时热重载）"
    } else {
        ""
    };
    Ok(format!(
        "已{}：{}{suffix}",
        if enable { "启用" } else { "停用" },
        target_ids.join(", ")
    ))
}

pub(super) fn remove_cmd(packs: &[String], yes: bool) -> Result<()> {
    let config = load_config()?;
    let target_ids: Vec<String> = if packs.is_empty() && ui::is_interactive() {
        let rows = collect_rows(&config);
        let pool: Vec<&PackRow> = rows.iter().filter(|r| r.installed).collect();
        if pool.is_empty() {
            println!("本地尚未安装任何分类词包。");
            return Ok(());
        }
        let entries: Vec<ListEntry> = pool
            .iter()
            .map(|r| ListEntry {
                label: display_id(&r.id),
                badge: ui::human_size(r.size_bytes),
                badge_tone: Tone::Warn,
                summary: format!("{} {}（{} 词）", role_tag(r), r.title, r.entries),
                search_text: format!("{} {}", r.id, r.title),
                active: false,
                detail_title: format!("{}（{}）", r.title, r.id),
                detail_lines: vec![
                    DetailLine::kv("大小", ui::human_size(r.size_bytes), Tone::Warn),
                    DetailLine::kv("路径", r.path.display().to_string(), Tone::Muted),
                    DetailLine::Blank,
                    DetailLine::text(&r.desc),
                ],
            })
            .collect();
        let Some(indices) = tui::multi_select_once(
            "选择要删除的本地词包",
            "pliers dict remove",
            &entries,
            &vec![false; pool.len()],
        )?
        else {
            return Err(ui::cancelled());
        };
        if indices.is_empty() {
            println!("没有勾选任何词包。");
            return Ok(());
        }
        indices.into_iter().map(|i| pool[i].id.clone()).collect()
    } else if packs.is_empty() {
        return Err("请指定要删除的词包名（运行 `pliers dict list` 查看）".into());
    } else {
        packs.to_vec()
    };

    if !yes {
        if !io::stdin().is_terminal() {
            return Err("非交互终端删除词包请显式加 `--yes`".into());
        }
        if ui::is_interactive() {
            let msg = format!("确认删除本地词包 [{}]？", target_ids.join(", "));
            if !tui::confirm_once("确认删除词包", &msg, true, false)? {
                println!("已取消。");
                return Ok(());
            }
        } else {
            print!("确认删除本地词包 [{}]？[y/N] ", target_ids.join(", "));
            io::stdout().flush()?;
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                println!("已取消。");
                return Ok(());
            }
        }
    }

    let msg = remove_inner(&target_ids, false)?;
    println!("{} {msg}", ui::good("✓"));
    Ok(())
}

pub(super) fn remove_quiet(target_ids: &[String]) -> Result<String> {
    remove_inner(target_ids, true)
}

fn remove_inner(target_ids: &[String], quiet: bool) -> Result<String> {
    let mut config = load_config()?;
    let packs_dir = config.packs_dir();
    let mut to_remove: Vec<(String, PackKind, PathBuf)> = Vec::new();
    for id in target_ids {
        validate_id(id)?;
        let kind = find_installed_kind(&packs_dir, id)?;
        let path = pack_path(&packs_dir, kind, id);
        if !path.is_file() {
            return Err(format!("本地未安装词包 {id:?}").into());
        }
        to_remove.push((id.clone(), kind, path));
    }

    let mut cn_rm = Vec::new();
    let mut en_rm = Vec::new();
    for (id, kind, path) in to_remove {
        std::fs::remove_file(&path)?;
        for suffix in ["-wal", "-shm", "-journal", ".asset-sha256"] {
            let sidecar = PathBuf::from(format!("{}{suffix}", path.display()));
            let _ = std::fs::remove_file(sidecar);
        }
        if !quiet {
            println!("{} 已删除 {}（{}）", ui::good("✓"), id, path.display());
        }
        match kind {
            PackKind::Pinyin => cn_rm.push(id),
            PackKind::English => en_rm.push(id),
        }
    }

    let mut synced_via_set = false;
    synced_via_set |= persist_enabled_removals(&mut config, PackKind::Pinyin, &cn_rm, quiet)?;
    synced_via_set |= persist_enabled_removals(&mut config, PackKind::English, &en_rm, quiet)?;
    if !synced_via_set {
        reload_running_if_any(quiet);
    }
    Ok(format!("已删除：{}", target_ids.join(", ")))
}

pub(super) fn import_cmd(
    files: &[String],
    kind_raw: &str,
    name: Option<&str>,
    force: bool,
) -> Result<()> {
    if files.is_empty() {
        return Err("请提供要导入的词表文件（例如：`pliers dict import my.txt --kind english --name my-terms`）".into());
    }
    let kind = PackKind::parse(kind_raw)
        .ok_or_else(|| format!("不认识的词包类型 {kind_raw:?}（可选：pinyin | english）"))?;

    let first_path = PathBuf::from(&files[0]);
    let inferred_name = first_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("custom")
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();
    let id = name.map(str::to_string).unwrap_or(inferred_name);
    validate_id(&id)?;

    let mut config = load_config()?;
    let packs_dir = config.packs_dir();
    let target = pack_path(&packs_dir, kind, &id);
    if target.is_file() && !force {
        return Err(format!(
            "词包 {id:?} 已存在（{}），想覆盖请加 `--force`",
            target.display()
        )
        .into());
    }

    let (dest, count) = match kind {
        PackKind::English => {
            if files.len() > 1 {
                return Err("导入英文词包一次指定一个文本文件即可".into());
            }
            import_english_pack(&packs_dir, &id, &first_path)?
        }
        PackKind::Pinyin => {
            let sources: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
            import_pinyin_pack(&packs_dir, &id, &sources)?
        }
    };

    let synced_via_set =
        persist_enabled_additions(&mut config, kind, std::slice::from_ref(&id), false)?;
    if !synced_via_set {
        reload_running_if_any(false);
    }
    println!(
        "{} 已导入{}词包 {}（{} 词）→ {}",
        ui::good("✓"),
        kind.label(),
        id,
        count,
        dest.display()
    );
    Ok(())
}

pub(super) fn update_cmd(packs: &[String], force: bool, mirror: Option<&str>) -> Result<()> {
    let config = load_config()?;
    let packs_dir = config.packs_dir();
    let targets: Vec<String> = if packs.is_empty() || packs.iter().any(|s| s == "all") {
        let mut list: Vec<String> = CATALOG
            .iter()
            .filter(|spec| pack_path(&packs_dir, spec.kind, spec.id).is_file())
            .map(|spec| spec.id.to_string())
            .collect();
        if english::path().is_file() {
            list.push("en-common".to_string());
        }
        list
    } else {
        expand_install_targets(packs)?
    };
    if targets.is_empty() {
        println!("本地尚未安装任何官方分类词包（运行 `pliers dict` 安装）");
        return Ok(());
    }
    let mut updated = 0usize;
    for id in &targets {
        if id == "en-common" {
            if fetch::update_english(mirror, force)? {
                updated += 1;
            }
            continue;
        }
        let spec = find_spec(id).expect("目标已校验");
        if update_pack_spec(&config, spec, force, mirror)? {
            updated += 1;
        }
    }
    if updated > 0 {
        reload_running_if_any(false);
        println!("\n{} 更新了 {updated} 个词包", ui::good("✓"));
    } else {
        println!("\n{} 所有已安装词包均为最新，未做修改", ui::good("✓"));
    }
    Ok(())
}

pub(super) fn update_pack_spec(
    config: &Config,
    spec: &PackSpec,
    force: bool,
    mirror: Option<&str>,
) -> Result<bool> {
    if spec.source == PackSource::PinyinBuiltin {
        install_pack_spec(config, spec, true, false, None, mirror)?;
        return Ok(true);
    }
    let dest = pack_path(&config.packs_dir(), spec.kind, spec.id);
    let official = release_url(spec);
    match fetch::download_url_if_changed(&official, &dest, None, mirror, force) {
        Ok(false) => {
            println!(
                "{} {}（{}）已经是最新的，跳过",
                ui::dim("·"),
                spec.id,
                spec.title
            );
            Ok(false)
        }
        Ok(true) => {
            let cnt = count_entries(spec.kind, &dest);
            println!(
                "{} {}（{}）已更新（{} 词）→ {}",
                ui::good("✓"),
                spec.id,
                spec.title,
                cnt,
                dest.display()
            );
            Ok(true)
        }
        Err(_) => {
            install_pack_spec(config, spec, true, false, None, mirror)?;
            Ok(true)
        }
    }
}
