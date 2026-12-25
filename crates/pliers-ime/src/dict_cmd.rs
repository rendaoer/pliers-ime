//! `pliers dict`：本地分类词库与词包管理器。
//!
//! * `pliers dict [list] [--json]`                     —— 列出全部官方词包与本地自定义词包
//! * `pliers dict install <包名...|all|cn|en> [选项]`   —— 下载安装词包（在线优先 + 离线/构建兜底）并启用
//! * `pliers dict enable <包名...>`                     —— 启用已安装的本地词包并热重载
//! * `pliers dict disable <包名...>`                    —— 停用词包（保留本地文件）并热重载
//! * `pliers dict remove <包名...> [--yes]`             —— 删除本地词包文件并从启用列表移除
//! * `pliers dict import <文件...> --kind <kind> [...]` —— 导入本地自定义词包（中文或英文）
//! * `pliers dict update [包名...|all]`                 —— 更新已安装的官方词包
//! * `pliers dict dir`                                  —— 打印本地词包目录

use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use pliers_engine::Config;
use pliers_engine::packs::{
    CATALOG, PackKind, PackSource, PackSpec, active_pack_paths, count_entries, find_spec,
    import_english_pack, import_pinyin_pack, install_builtin_english_pack, installed_packs,
    pack_path, release_url, validate_id,
};

use crate::args::{FlagSpec, Parsed};
use crate::{client, english, fetch, help, pick, ui, wizard};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const FROST_MIRRORS: &[&str] = &[
    "https://raw.githubusercontent.com/gaboolic/rime-frost/master/cn_dicts",
    "https://cdn.jsdelivr.net/gh/gaboolic/rime-frost@master/cn_dicts",
];
const ICE_MIRRORS: &[&str] = &[
    "https://raw.githubusercontent.com/iDvel/rime-ice/main/cn_dicts",
    "https://cdn.jsdelivr.net/gh/iDvel/rime-ice@main/cn_dicts",
];
const WANXIANG_MIRRORS: &[&str] = &[
    "https://raw.githubusercontent.com/amzxyz/rime_wanxiang/wanxiang/dicts",
    "https://gh-proxy.com/https://raw.githubusercontent.com/amzxyz/rime_wanxiang/wanxiang/dicts",
    "https://ghproxy.net/https://raw.githubusercontent.com/amzxyz/rime_wanxiang/wanxiang/dicts",
];
const ZHWIKI_API_URL: &str =
    "https://api.github.com/repos/felixonmars/fcitx5-pinyin-zhwiki/releases/latest";

pub fn command(args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("-h" | "--help" | "help") => {
            print!("{}", help::subcommand("dict"));
            Ok(())
        }
        None => list(&[]),
        Some("list" | "ls") => list(&args[1..]),
        Some("install" | "add" | "fetch") => install_cmd(&args[1..]),
        Some("enable") => toggle_enabled(&args[1..], true),
        Some("disable") => toggle_enabled(&args[1..], false),
        Some("remove" | "rm" | "uninstall") => remove_cmd(&args[1..]),
        Some("import") => import_cmd(&args[1..]),
        Some("update") => update_cmd(&args[1..]),
        Some("dir") => {
            let config = Config::load()?;
            println!("{}", config.packs_dir().display());
            Ok(())
        }
        // 兼容老写法提示
        Some("build") => crate::dict::build_command(&args[1..]),
        Some("status") => crate::status::status_command(&args[1..]),
        Some("path") => crate::status::path_command(&args[1..]),
        Some(flag) if flag.starts_with('-') => list(args),
        Some(other) => {
            let guess = ui::suggest(
                other,
                &[
                    "list", "install", "enable", "disable", "remove", "import", "update", "dir",
                ],
                2,
            )
            .map(|s| format!("，你是不是想输 `pliers dict {s}`"))
            .unwrap_or_default();
            Err(format!(
                "不认识的 `pliers dict` 子命令 {other:?}{guess}（运行 `pliers dict --help` 查看）"
            )
            .into())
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

fn list(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[FlagSpec::switch("json", Some('j'))], "dict list")?;
    if parsed.help {
        print!("{}", help::subcommand("dict"));
        return Ok(());
    }
    parsed.ensure_max_positional(0, "dict list")?;

    let config = Config::load()?;
    let rows = collect_rows(&config);

    if parsed.has("json") {
        let items: Vec<String> = rows
            .iter()
            .map(|r| {
                ui::json_object(&[
                    ("id", ui::json_str(&r.id)),
                    ("kind", ui::json_str(r.kind.as_str())),
                    ("official", r.official.to_string()),
                    ("title", ui::json_str(&r.title)),
                    ("installed", r.installed.to_string()),
                    ("enabled", r.enabled.to_string()),
                    ("entries", r.entries.to_string()),
                    ("size_bytes", r.size_bytes.to_string()),
                    ("path", ui::json_str(&r.path.display().to_string())),
                ])
            })
            .collect();
        println!(
            "{}",
            ui::json_object(&[
                ("packs_dir", ui::json_str(&config.packs_dir().display().to_string())),
                ("pinyin_db", ui::json_str(&config.dict_path().display().to_string())),
                ("pinyin_db_exists", config.dict_path().is_file().to_string()),
                ("english_db", ui::json_str(&config.english_path().display().to_string())),
                ("english_db_exists", config.english_path().is_file().to_string()),
                ("packs", format!("[{}]", items.join(", "))),
            ])
        );
        return Ok(());
    }

    println!("{}", ui::heading("基础词库文件"));
    for (label, path, desc) in [
        ("pinyin.db", config.dict_path(), "全量拼音整库（可选，与分类词包互补）"),
        ("english.db", config.english_path(), "通用英语词表（约 2.5 万高频词）"),
        ("wubi.db", config.wubi_path(), "五笔/码表库（需 pliers build wubi 自建）"),
    ] {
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
            ui::bold(pick::pad(label, 14)),
            pick::pad(&state, 18),
            ui::dim(desc)
        );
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
                ui::command(pick::pad(&row.id, 14)),
                pick::pad(&badge, 12),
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
        ui::dim("常用：pliers dict install <包名> | enable/disable <包名> | remove <包名> | import <文件> --kind pinyin|english")
    );
    Ok(())
}

fn expand_install_targets(raw: &[String]) -> Result<Vec<String>> {
    if raw.is_empty() {
        return Err("请指定要安装的词包名（如 `cn-base`、`en-os`，或 `all` / `cn` / `en`）".into());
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

fn install_cmd(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[
        FlagSpec::switch("force", Some('f')),
        FlagSpec::switch("offline", None),
        FlagSpec::value("mirror", Some('m')),
        FlagSpec::value("url", Some('u')),
    ];
    let parsed = Parsed::parse(args, SPECS, "dict install")?;
    if parsed.help {
        print!("{}", help::subcommand("dict"));
        return Ok(());
    }

    let targets = if parsed.positional.is_empty() && wizard::interactive() {
        let options: Vec<(&str, &str, bool)> = CATALOG
            .iter()
            .map(|s| (s.id, s.title, s.default_selected))
            .collect();
        let Some(indices) = wizard::choose_many("选择要安装/更新的分类词包：", &options)? else {
            return Err(wizard::cancelled());
        };
        if indices.is_empty() {
            println!("没有勾选任何词包。");
            return Ok(());
        }
        indices.into_iter().map(|i| CATALOG[i].id.to_string()).collect()
    } else {
        expand_install_targets(&parsed.positional)?
    };

    if parsed.value("url").is_some() && targets.len() > 1 {
        return Err("`--url` 一次只能用于单个词包".into());
    }

    let mut config = Config::load()?;
    let force = parsed.has("force");
    let offline = parsed.has("offline");
    let mirror = parsed.value("mirror");
    let url = parsed.value("url");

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

    persist_enabled_additions(&mut config, PackKind::Pinyin, &installed_cn)?;
    persist_enabled_additions(&mut config, PackKind::English, &installed_en)?;
    reload_running_if_any();
    println!(
        "\n{} 完成（若输入法正在运行已自动热重载）",
        ui::good("✓")
    );
    Ok(())
}

/// 供 `pliers init` 调用：安装指定官方词包（不重复写 config，由调用方统一写入启用列表）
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
            println!("{} en-common（{}）已存在，跳过", ui::dim("·"), dest.display());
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

fn install_pack_spec(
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
                        "{} Release 预构建包暂不可用（{first}），改为直接从 rime-frost 语料本地构建 {}…",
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

/// 从 `felixonmars/fcitx5-pinyin-zhwiki` 最新 Release 元数据中解析 `zhwiki-*.dict.yaml` 下载地址
fn resolve_zhwiki_yaml_url() -> Result<String> {
    let out = std::process::Command::new("curl")
        .args(["-fsSL", "--max-time", "15", ZHWIKI_API_URL])
        .output()
        .map_err(|e| format!("无法调用 curl 查询 zhwiki Release：{e}"))?;
    if !out.status.success() {
        return Err("查询 felixonmars/fcitx5-pinyin-zhwiki 最新 Release 失败".into());
    }
    let body = String::from_utf8_lossy(&out.stdout);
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
        (false, false) => Err(format!(
            "本地找不到词包 {id:?}（运行 `pliers dict list` 查看已有词包）"
        )
        .into()),
    }
}

fn toggle_enabled(args: &[String], enable: bool) -> Result<()> {
    let verb = if enable { "dict enable" } else { "dict disable" };
    let parsed = Parsed::parse(args, &[], verb)?;
    if parsed.help {
        print!("{}", help::subcommand("dict"));
        return Ok(());
    }
    if parsed.positional.is_empty() {
        return Err(format!("请指定要{}的词包名（运行 `pliers dict list` 查看）", if enable { "启用" } else { "停用" }).into());
    }

    let mut config = Config::load()?;
    let packs_dir = config.packs_dir();
    let mut cn_targets = Vec::new();
    let mut en_targets = Vec::new();
    for id in &parsed.positional {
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

    if enable {
        persist_enabled_additions(&mut config, PackKind::Pinyin, &cn_targets)?;
        persist_enabled_additions(&mut config, PackKind::English, &en_targets)?;
    } else {
        persist_enabled_removals(&mut config, PackKind::Pinyin, &cn_targets)?;
        persist_enabled_removals(&mut config, PackKind::English, &en_targets)?;
    }
    reload_running_if_any();
    println!(
        "{} 已{}：{}",
        ui::good("✓"),
        if enable { "启用" } else { "停用" },
        parsed.positional.join(", ")
    );
    Ok(())
}

fn remove_cmd(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[FlagSpec::switch("yes", Some('y'))], "dict remove")?;
    if parsed.help {
        print!("{}", help::subcommand("dict"));
        return Ok(());
    }
    if parsed.positional.is_empty() {
        return Err("请指定要删除的词包名（运行 `pliers dict list` 查看）".into());
    }

    let mut config = Config::load()?;
    let packs_dir = config.packs_dir();
    let mut to_remove: Vec<(String, PackKind, PathBuf)> = Vec::new();
    for id in &parsed.positional {
        validate_id(id)?;
        let kind = find_installed_kind(&packs_dir, id)?;
        let path = pack_path(&packs_dir, kind, id);
        if !path.is_file() {
            return Err(format!("本地未安装词包 {id:?}").into());
        }
        to_remove.push((id.clone(), kind, path));
    }

    if !parsed.has("yes") {
        if !io::stdin().is_terminal() {
            return Err("非交互终端删除词包请显式加 `--yes`".into());
        }
        let names: Vec<&str> = to_remove.iter().map(|(id, _, _)| id.as_str()).collect();
        print!("确认删除本地词包 [{}]？[y/N] ", names.join(", "));
        io::stdout().flush()?;
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("已取消。");
            return Ok(());
        }
    }

    let mut cn_rm = Vec::new();
    let mut en_rm = Vec::new();
    for (id, kind, path) in to_remove {
        std::fs::remove_file(&path)?;
        for suffix in ["-wal", "-shm", "-journal", ".asset-sha256"] {
            let sidecar = PathBuf::from(format!("{}{suffix}", path.display()));
            let _ = std::fs::remove_file(sidecar);
        }
        println!("{} 已删除 {}（{}）", ui::good("✓"), id, path.display());
        match kind {
            PackKind::Pinyin => cn_rm.push(id),
            PackKind::English => en_rm.push(id),
        }
    }

    persist_enabled_removals(&mut config, PackKind::Pinyin, &cn_rm)?;
    persist_enabled_removals(&mut config, PackKind::English, &en_rm)?;
    reload_running_if_any();
    Ok(())
}

fn import_cmd(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[
        FlagSpec::value("kind", Some('k')),
        FlagSpec::value("name", Some('n')),
        FlagSpec::switch("force", Some('f')),
    ];
    let parsed = Parsed::parse(args, SPECS, "dict import")?;
    if parsed.help {
        print!("{}", help::subcommand("dict"));
        return Ok(());
    }
    if parsed.positional.is_empty() {
        return Err("请提供要导入的词表文件（例如：`pliers dict import my.txt --kind english --name my-terms`）".into());
    }
    let kind_raw = parsed
        .value("kind")
        .ok_or("请用 `--kind pinyin` 或 `--kind english` 指定词包类型")?;
    let kind = PackKind::parse(kind_raw)
        .ok_or_else(|| format!("不认识的词包类型 {kind_raw:?}（可选：pinyin | english）"))?;

    let first_path = PathBuf::from(&parsed.positional[0]);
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
    let id = parsed
        .value("name")
        .map(str::to_string)
        .unwrap_or(inferred_name);
    validate_id(&id)?;

    let mut config = Config::load()?;
    let packs_dir = config.packs_dir();
    let target = pack_path(&packs_dir, kind, &id);
    if target.is_file() && !parsed.has("force") {
        return Err(format!("词包 {id:?} 已存在（{}），想覆盖请加 `--force`", target.display()).into());
    }

    let (dest, count) = match kind {
        PackKind::English => {
            if parsed.positional.len() > 1 {
                return Err("导入英文词包一次指定一个文本文件即可".into());
            }
            import_english_pack(&packs_dir, &id, &first_path)?
        }
        PackKind::Pinyin => {
            let sources: Vec<PathBuf> = parsed.positional.iter().map(PathBuf::from).collect();
            import_pinyin_pack(&packs_dir, &id, &sources)?
        }
    };

    persist_enabled_additions(&mut config, kind, std::slice::from_ref(&id))?;
    reload_running_if_any();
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

fn update_cmd(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::value("mirror", Some('m'))];
    let parsed = Parsed::parse(args, SPECS, "dict update")?;
    if parsed.help {
        print!("{}", help::subcommand("dict"));
        return Ok(());
    }
    let config = Config::load()?;
    let packs_dir = config.packs_dir();
    let targets: Vec<String> = if parsed.positional.is_empty()
        || parsed.positional.iter().any(|s| s == "all")
    {
        CATALOG
            .iter()
            .filter(|spec| pack_path(&packs_dir, spec.kind, spec.id).is_file())
            .map(|spec| spec.id.to_string())
            .collect()
    } else {
        expand_install_targets(&parsed.positional)?
    };
    if targets.is_empty() {
        println!("本地尚未安装任何官方分类词包（运行 `pliers dict install cn-base en-os` 安装）");
        return Ok(());
    }
    let mirror = parsed.value("mirror");
    for id in &targets {
        if id == "en-common" {
            install_en_common(true, false, None, mirror)?;
            continue;
        }
        let spec = find_spec(id).expect("目标已校验");
        install_pack_spec(&config, spec, true, false, None, mirror)?;
    }
    reload_running_if_any();
    println!("\n{} 更新完成", ui::good("✓"));
    Ok(())
}

/// 将新增包写入 `dict.packs` 或 `english.packs`（若配置为空则把当前已安装列表一并显式化）
fn persist_enabled_additions(config: &mut Config, kind: PackKind, additions: &[String]) -> Result<()> {
    if additions.is_empty() {
        return Ok(());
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
        current.clone()
    };
    for id in additions {
        if !next.iter().any(|old| old == id) {
            next.push(id.clone());
        }
    }
    write_pack_list_setting(config, kind, next)
}

fn persist_enabled_removals(config: &mut Config, kind: PackKind, removals: &[String]) -> Result<()> {
    if removals.is_empty() {
        return Ok(());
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
        current.clone()
    };
    next.retain(|id| !removals.iter().any(|r| r == id));
    write_pack_list_setting(config, kind, next)
}

fn write_pack_list_setting(config: &mut Config, kind: PackKind, list: Vec<String>) -> Result<()> {
    let key = match kind {
        PackKind::Pinyin => "dict.packs",
        PackKind::English => "english.packs",
    };
    match kind {
        PackKind::Pinyin => config.dict.packs = list.clone(),
        PackKind::English => config.english.packs = list.clone(),
    }
    let cfg_path = pliers_engine::config::config_path();
    if pliers_engine::config::config_is_read_only(&cfg_path) {
        println!(
            "{} {} 为只读配置（Nix/Hjem 管理），请在你的 Nix 配置里同步设置 `{key} = {:?}`",
            ui::warn("!"),
            cfg_path.display(),
            list
        );
        return Ok(());
    }
    if !cfg_path.exists() {
        crate::config_cmd::write_template(false)?;
    }
    pliers_engine::config::write_setting(&cfg_path, key, &list.join(","))?;
    Ok(())
}

fn reload_running_if_any() {
    let _ = client::ask("reload");
}
