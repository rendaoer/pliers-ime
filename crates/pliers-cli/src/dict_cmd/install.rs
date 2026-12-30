//! 词包安装、Rime 词典构建与内置词包释放。

use std::path::Path;

use pliers_engine::Config;
use pliers_engine::packs::{
    CATALOG, PackKind, PackSource, PackSpec, count_entries, find_spec, import_pinyin_pack,
    install_builtin_english_pack, install_builtin_pinyin_pack, pack_path, release_url,
};

use super::manage::display_id;
use super::{Result, collect_rows, load_config, persist_enabled_additions, reload_running_if_any};
use crate::tui::{self, DetailLine, ListEntry, Tone};
use crate::{english, fetch, ui};

const FROST_MIRRORS: &[&str] = &[
    "https://raw.githubusercontent.com/gaboolic/rime-frost/master/cn_dicts",
    "https://cdn.jsdelivr.net/gh/gaboolic/rime-frost@master/cn_dicts",
];
const ICE_MIRRORS: &[&str] = &[
    "https://raw.githubusercontent.com/iDvel/rime-ice/main/cn_dicts",
    "https://cdn.jsdelivr.net/gh/iDvel/rime-ice@master/cn_dicts",
];
const WANXIANG_MIRRORS: &[&str] = &[
    "https://raw.githubusercontent.com/amzxyz/rime_wanxiang/wanxiang/dicts",
    "https://gh-proxy.com/https://raw.githubusercontent.com/amzxyz/rime_wanxiang/wanxiang/dicts",
    "https://ghproxy.net/https://raw.githubusercontent.com/amzxyz/rime_wanxiang/wanxiang/dicts",
];
const ZHWIKI_API_URL: &str =
    "https://api.github.com/repos/felixonmars/fcitx5-pinyin-zhwiki/releases/latest";

pub(super) fn expand_install_targets(raw: &[String]) -> Result<Vec<String>> {
    if raw.is_empty() {
        return Err(
            "请指定要安装的词包名（如 `cn-wanxiang`、`en-os`，或 `all` / `cn` / `en`）".into(),
        );
    }
    let mut out = Vec::new();
    for item in raw {
        match item.as_str() {
            "all" => {
                for spec in CATALOG {
                    if !out.iter().any(|x| x == spec.id) {
                        out.push(spec.id.to_string());
                    }
                }
            }
            "cn" | "pinyin" => {
                for spec in CATALOG.iter().filter(|s| s.kind == PackKind::Pinyin) {
                    if !out.iter().any(|x| x == spec.id) {
                        out.push(spec.id.to_string());
                    }
                }
            }
            "en" | "english" => {
                for spec in CATALOG.iter().filter(|s| s.kind == PackKind::English) {
                    if !out.iter().any(|x| x == spec.id) {
                        out.push(spec.id.to_string());
                    }
                }
            }
            "en-common" => {
                if !out.iter().any(|x| x == "en-common") {
                    out.push("en-common".to_string());
                }
            }
            id => {
                if find_spec(id).is_none() {
                    let known: Vec<&str> = CATALOG
                        .iter()
                        .map(|s| s.id)
                        .chain(["all", "cn", "en", "en-common"])
                        .collect();
                    let guess = ui::suggest(id, &known, 2)
                        .map(|s| format!("，你是不是想输 `{s}`"))
                        .unwrap_or_default();
                    return Err(format!(
                        "不认识的词包 {id:?}{guess}（运行 `pliers dict list` 查看全部词包）"
                    )
                    .into());
                }
                if !out.iter().any(|x| x == id) {
                    out.push(id.to_string());
                }
            }
        }
    }
    Ok(out)
}

pub(super) fn install_cmd(
    packs: &[String],
    force: bool,
    offline: bool,
    mirror: Option<&str>,
    url: Option<&str>,
) -> Result<()> {
    let targets = if packs.is_empty() && ui::is_interactive() {
        let preview_cfg = load_config()?;
        let rows = collect_rows(&preview_cfg);
        let any_cn_installed = rows
            .iter()
            .any(|r| r.kind == PackKind::Pinyin && r.installed);
        let any_en_installed = rows
            .iter()
            .any(|r| r.kind == PackKind::English && r.installed);

        let entries: Vec<ListEntry> = CATALOG
            .iter()
            .map(|spec| {
                let row = rows.iter().find(|r| r.id == spec.id);
                let (state, tone) = match row {
                    Some(r) if r.enabled => ("已启用", Tone::Good),
                    Some(r) if r.installed => ("已装/停用", Tone::Warn),
                    _ => ("未安装", Tone::Muted),
                };
                let role = if spec.kind == PackKind::English {
                    "[英文]"
                } else if spec.is_base {
                    "[主词库]"
                } else {
                    "[扩展]"
                };
                ListEntry {
                    label: display_id(spec.id),
                    badge: state.into(),
                    badge_tone: tone,
                    summary: format!("{role} {}（{}）", spec.title, spec.size_hint),
                    search_text: format!("{} {} {role}", spec.id, spec.title),
                    active: false,
                    detail_title: format!("{}（{}）", spec.title, spec.id),
                    detail_lines: vec![
                        DetailLine::kv("角色", role, Tone::Accent),
                        DetailLine::kv("预计大小", spec.size_hint, Tone::Normal),
                        DetailLine::Blank,
                        DetailLine::text(spec.desc),
                    ],
                }
            })
            .collect();
        let initial_checked: Vec<bool> = CATALOG
            .iter()
            .map(|s| {
                let installed = rows.iter().any(|r| r.id == s.id && r.installed);
                let default_on = match s.kind {
                    PackKind::Pinyin => !any_cn_installed && s.default_selected,
                    PackKind::English => !any_en_installed && s.default_selected,
                };
                default_on && !installed
            })
            .collect();

        let Some(indices) = tui::multi_select_once(
            "选择要下载安装的词包",
            "pliers dict install",
            &entries,
            &initial_checked,
        )?
        else {
            return Err(ui::cancelled());
        };
        if indices.is_empty() {
            println!("没有勾选任何词包。");
            return Ok(());
        }
        indices
            .into_iter()
            .map(|i| CATALOG[i].id.to_string())
            .collect()
    } else {
        expand_install_targets(packs)?
    };

    if url.is_some() && targets.len() > 1 {
        return Err("`--url` 一次只能用于单个词包".into());
    }

    let mut config = load_config()?;
    let mut installed_cn = Vec::new();
    let mut installed_en = Vec::new();
    for id in &targets {
        if id == "en-common" {
            install_en_common(force, offline, url, mirror)?;
            continue;
        }
        let spec = find_spec(id).expect("目标已校验");
        install_pack_spec(&config, spec, force, offline, url, mirror)?;
        match spec.kind {
            PackKind::Pinyin => installed_cn.push(spec.id.to_string()),
            PackKind::English => installed_en.push(spec.id.to_string()),
        }
    }

    let mut synced_via_set = false;
    synced_via_set |=
        persist_enabled_additions(&mut config, PackKind::Pinyin, &installed_cn, false)?;
    synced_via_set |=
        persist_enabled_additions(&mut config, PackKind::English, &installed_en, false)?;
    if !synced_via_set {
        reload_running_if_any(false);
    }
    println!("{} 词包安装完成", ui::good("✓"));
    Ok(())
}

/// 供 `pliers init` / `pliers doctor` 调用
pub fn install_pack_for_init(
    config: &Config,
    id: &str,
    force: bool,
    offline: bool,
    mirror: Option<&str>,
) -> Result<()> {
    if id == "en-common" {
        return install_en_common(force, offline, None, mirror);
    }
    let spec = find_spec(id).ok_or_else(|| format!("不认识的词包：{id}"))?;
    install_pack_spec(config, spec, force, offline, None, mirror)
}

fn install_en_common(
    force: bool,
    offline: bool,
    url: Option<&str>,
    mirror: Option<&str>,
) -> Result<()> {
    if offline {
        let dest = english::path();
        if dest.exists() && !force {
            println!(
                "{} en-common（{}）已存在，跳过",
                ui::dim("·"),
                dest.display()
            );
            return Ok(());
        }
        let words = pliers_engine::english::parse_list(pliers_engine::english::BUILTIN);
        pliers_engine::english::write_db(&dest, &words)?;
        println!(
            "{} en-common 已从内置离线词表写入 {}（{} 词）",
            ui::good("✓"),
            dest.display(),
            words.len()
        );
        return Ok(());
    }
    if url.is_some() || mirror.is_some() {
        fetch::install("english", url, mirror, force)?;
    } else {
        english::install_if_missing(force)?;
    }
    Ok(())
}

pub(super) fn install_pack_spec(
    config: &Config,
    spec: &PackSpec,
    force: bool,
    offline: bool,
    explicit_url: Option<&str>,
    mirror: Option<&str>,
) -> Result<()> {
    let packs_dir = config.packs_dir();
    let dest = pack_path(&packs_dir, spec.kind, spec.id);
    if dest.is_file() && !force {
        println!(
            "{} {}（{}）已存在（{} 词），跳过（加 --force 覆盖）",
            ui::dim("·"),
            spec.id,
            spec.title,
            count_entries(spec.kind, &dest)
        );
        return Ok(());
    }

    match spec.kind {
        PackKind::English => {
            if !offline {
                let official = release_url(spec);
                match fetch::download_url(&official, &dest, explicit_url, mirror) {
                    Ok(()) => {
                        let cnt = count_entries(PackKind::English, &dest);
                        println!(
                            "{} {}（{}）在线下载完成（{} 词）→ {}",
                            ui::good("✓"),
                            spec.id,
                            spec.title,
                            cnt,
                            dest.display()
                        );
                        return Ok(());
                    }
                    Err(e) => {
                        let first = e.lines().next().unwrap_or("下载失败");
                        println!(
                            "{} {} 在线下载未拿到（{first}），自动使用内置离线词包兜底",
                            ui::warn("!"),
                            spec.id
                        );
                    }
                }
            }
            let path = install_builtin_english_pack(&packs_dir, spec)?;
            let cnt = count_entries(PackKind::English, &path);
            println!(
                "{} {}（{}）已安装（{} 词）→ {}",
                ui::good("✓"),
                spec.id,
                spec.title,
                cnt,
                path.display()
            );
            Ok(())
        }
        PackKind::Pinyin => {
            if spec.source == PackSource::PinyinBuiltin {
                let (path, cnt) = install_builtin_pinyin_pack(&packs_dir, spec)?;
                println!(
                    "{} {}（{}）已从内置词表离线安装（{} 词）→ {}",
                    ui::good("✓"),
                    spec.id,
                    spec.title,
                    cnt,
                    path.display()
                );
                return Ok(());
            }
            if offline {
                return Err(format!(
                    "中文词包 {} 没有内置在二进制里，离线模式请用 `pliers dict import <词表> --kind pinyin --name {}` 导入",
                    spec.id, spec.id
                )
                .into());
            }
            let official = release_url(spec);
            println!("{} 正在下载 {}（{}）…", ui::dim("→"), spec.id, spec.title);
            match fetch::download_url(&official, &dest, explicit_url, mirror) {
                Ok(()) => {
                    let cnt = count_entries(PackKind::Pinyin, &dest);
                    println!(
                        "{} {}（{}）下载完成（{} 词）→ {}",
                        ui::good("✓"),
                        spec.id,
                        spec.title,
                        cnt,
                        dest.display()
                    );
                    Ok(())
                }
                Err(e) if explicit_url.is_none() && !spec.rime_files.is_empty() => {
                    let first = e.lines().next().unwrap_or("Release 资产暂不可用");
                    println!(
                        "{} Release 预构建包暂不可用（{first}），改为直接从上游语料本地构建 {}…",
                        ui::warn("!"),
                        spec.id
                    );
                    build_pinyin_pack_from_rime(&packs_dir, spec)
                }
                Err(e) => Err(format!("下载 {} 失败：{e}", spec.id).into()),
            }
        }
    }
}

fn build_pinyin_pack_from_rime(packs_dir: &Path, spec: &PackSpec) -> Result<()> {
    let tmp_dir = std::env::temp_dir().join(format!(
        "pliers-pack-build-{}-{}",
        spec.id,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir)?;

    let mut sources = Vec::new();
    match spec.source {
        PackSource::RimeFrost | PackSource::RimeIce | PackSource::RimeWanxiang => {
            let mirrors = match spec.source {
                PackSource::RimeFrost => FROST_MIRRORS,
                PackSource::RimeIce => ICE_MIRRORS,
                PackSource::RimeWanxiang => WANXIANG_MIRRORS,
                _ => unreachable!(),
            };
            for file in spec.rime_files {
                let dest = tmp_dir.join(format!("{file}.dict.yaml"));
                let mut last_err = String::new();
                let mut ok = false;
                for base in mirrors {
                    let url = format!("{base}/{file}.dict.yaml");
                    match pliers_engine::fetch::install(&url, &dest) {
                        Ok(()) => {
                            ok = true;
                            break;
                        }
                        Err(e) => last_err = e,
                    }
                }
                if !ok {
                    let _ = std::fs::remove_dir_all(&tmp_dir);
                    return Err(format!("拉取语料 {file}.dict.yaml 失败：{last_err}").into());
                }
                sources.push(dest);
            }
        }
        PackSource::ZhwikiRelease => {
            let url = resolve_zhwiki_yaml_url().inspect_err(|_| {
                let _ = std::fs::remove_dir_all(&tmp_dir);
            })?;
            let dest = tmp_dir.join("zhwiki.dict.yaml");
            fetch::download_url(&url, &dest, None, None).map_err(|e| {
                let _ = std::fs::remove_dir_all(&tmp_dir);
                format!("下载 zhwiki 词表失败：{e}")
            })?;
            sources.push(dest);
        }
        PackSource::LibimeArpa => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return Err(
                "cn-lm 统计语言模型由 Release 预构建分发（`pinyin-lm.db.zst`），暂无法直接从纯文本构建。\n\
                 请先确认 Release（`dict-latest`）已发布，或手动下载 fcitx5/libime 的 `lm_sc.arpa` 后运行：\n\
                 \x20 pliers-dict --arpa lm_sc.arpa --out ~/.local/share/pliers/packs/pinyin/cn-lm.db"
                    .into(),
            );
        }
        PackSource::PinyinBuiltin => {
            let (dest, count) = install_builtin_pinyin_pack(packs_dir, spec)?;
            println!(
                "{} {}（{}）离线构建完成（{} 词）→ {}",
                ui::good("✓"),
                spec.id,
                spec.title,
                count,
                dest.display()
            );
            return Ok(());
        }
        PackSource::EnglishBuiltin => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return Err("英文词包不走中文构建流程".into());
        }
    }

    let res = import_pinyin_pack(packs_dir, spec.id, &sources);
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let (dest, cnt) = res?;
    println!(
        "{} {}（{}）已由上游语料本地构建完成（{} 词）→ {}",
        ui::good("✓"),
        spec.id,
        spec.title,
        cnt,
        dest.display()
    );
    Ok(())
}

fn resolve_zhwiki_yaml_url() -> Result<String> {
    let body = pliers_engine::fetch::get_text(ZHWIKI_API_URL)
        .map_err(|e| format!("查询 felixonmars/fcitx5-pinyin-zhwiki 最新 Release 失败：{e}"))?;
    for token in body.split('"') {
        if token.starts_with("https://")
            && token.contains("/zhwiki-")
            && token.ends_with(".dict.yaml")
        {
            return Ok(token.to_string());
        }
    }
    Err("在 zhwiki 最新 Release 中未找到 zhwiki-*.dict.yaml 资产".into())
}
