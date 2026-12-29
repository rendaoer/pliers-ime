//! 字典的 `pinyin`（`pinyin.db` + `user.db`）与 `wubi`（`wubi.db`）构建与状态汇报。

use std::path::{Path, PathBuf};

use pliers_engine::{Config, Dict};

use crate::cli::DictKindArg;
use crate::tui::{self, ChoiceItem};
use crate::{config_cmd, english, ui};

const CORPUS_MIRRORS: &[&str] = &[
    "https://raw.githubusercontent.com/gaboolic/rime-frost/master/cn_dicts",
    "https://cdn.jsdelivr.net/gh/gaboolic/rime-frost@master/cn_dicts",
];
const CORPUS_FILES: &[&str] = &["8105", "41448", "base", "ext", "tencent", "others"];

fn fetch_corpus(name: &str, dest: &Path) -> Result<(), String> {
    let mut last = String::new();
    for base in CORPUS_MIRRORS {
        match pliers_engine::fetch::install(&format!("{base}/{name}.dict.yaml"), dest) {
            Ok(()) => return Ok(()),
            Err(e) => last = e,
        }
    }
    Err(format!("下载失败：{last}"))
}

/// 非交互初始化（`pliers init --yes`）
pub fn init_with(
    force: bool,
    build_it: bool,
    url: Option<&str>,
    mirror: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    let config = pliers_engine::config::config_path();
    if config.exists() && !force {
        println!("配置已存在（未覆盖）：{}", config.display());
    } else if !pliers_engine::config::config_is_read_only(&config) {
        config_cmd::write_template(force)?;
    }

    english::install_if_missing(force)?;

    if build_it {
        return build(false);
    }
    if url.is_some() {
        let dest = path();
        println!("正在下载拼音词库（支持断点续传）…");
        crate::fetch::install("pinyin", url, mirror, true)?;
        println!();
        describe_path(&dest)?;
        println!();
        println!(
            "{} 初始化完成，运行 {} 启动输入法",
            ui::good("✓"),
            ui::bold("pliers")
        );
        return Ok(());
    }

    let cfg = Config::load().unwrap_or_default();
    let default_cn: Vec<&str> = pliers_engine::packs::CATALOG
        .iter()
        .filter(|s| s.kind == pliers_engine::packs::PackKind::Pinyin && s.default_selected)
        .map(|s| s.id)
        .collect();
    let default_en: Vec<&str> = pliers_engine::packs::CATALOG
        .iter()
        .filter(|s| s.kind == pliers_engine::packs::PackKind::English && s.default_selected)
        .map(|s| s.id)
        .collect();

    println!(
        "正在安装默认大而全词库组合（中文：{}；英文：en-common + {}）…",
        default_cn.join(" + "),
        default_en.join(" + ")
    );
    let mut enabled_cn = Vec::new();
    for id in &default_cn {
        crate::dict_cmd::install_pack_for_init(&cfg, id, force, false, mirror)?;
        enabled_cn.push((*id).to_string());
    }
    let mut enabled_en = Vec::new();
    for id in &default_en {
        crate::dict_cmd::install_pack_for_init(&cfg, id, force, false, mirror)?;
        enabled_en.push((*id).to_string());
    }
    if !pliers_engine::config::config_is_read_only(&config) {
        if !enabled_cn.is_empty() {
            pliers_engine::config::write_setting(&config, "dict.packs", &enabled_cn.join(","))?;
        }
        if !enabled_en.is_empty() {
            pliers_engine::config::write_setting(&config, "english.packs", &enabled_en.join(","))?;
        }
    }
    println!();
    println!(
        "{} 初始化完成，运行 {} 启动输入法（随时可用 {} 管理词包）",
        ui::good("✓"),
        ui::bold("pliers"),
        ui::command("pliers dict")
    );
    Ok(())
}

/// `pliers dict build [pinyin|wubi|english] [文件] [--refresh] [--scheme ...]`
pub fn build_command(
    kind: Option<DictKindArg>,
    mut file: Option<String>,
    refresh: bool,
    scheme: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    let resolved_kind = match kind {
        Some(k) => k,
        None if ui::is_interactive() => {
            let choices = vec![
                ChoiceItem {
                    label: "pinyin".into(),
                    desc: "下载 rime-frost 语料并用 pliers-dict 构建单文件拼音整库".into(),
                    active: false,
                },
                ChoiceItem {
                    label: "english".into(),
                    desc: "用本地词表构建英文词库（省略文件时使用内置词表重建）".into(),
                    active: false,
                },
                ChoiceItem {
                    label: "wubi".into(),
                    desc: "用自己的码表文本构建五笔 / 郑码 / 仓颉码表库（wubi.db）".into(),
                    active: false,
                },
            ];
            let Some(idx) = tui::choose_once(
                "本地构建词库",
                "pliers dict build",
                "选择要在本地构建的 SQLite 词库类型",
                &choices,
                0,
            )?
            else {
                return Err(ui::cancelled());
            };
            let picked = match idx {
                0 => DictKindArg::Pinyin,
                1 => DictKindArg::English,
                _ => DictKindArg::Wubi,
            };
            if matches!(picked, DictKindArg::Wubi) && file.is_none() {
                let Some(input) = tui::input_once(
                    "码表文件路径",
                    "pliers dict build wubi",
                    "输入每行格式为 `词<TAB>码[<TAB>权重]` 的码表 .txt 文件路径",
                    "",
                )?
                else {
                    return Err(ui::cancelled());
                };
                let trimmed = input.trim();
                if trimmed.is_empty() {
                    return Err("没填码表路径".into());
                }
                file = Some(trimmed.to_string());
            }
            picked
        }
        None => {
            return Err("要构建哪一种？\n\
                   \x20     pliers dict build pinyin           拼音词库（下 rime-frost 语料，要 pliers-dict）\n\
                   \x20     pliers dict build wubi <码表.txt>  码表库（五笔/郑码/仓颉，要 pliers-dict）\n\
                   \x20     pliers dict build english [词表]   英文词表（不给词表就用二进制里那份兜底）"
                .into());
        }
    };

    match resolved_kind {
        DictKindArg::Pinyin => build(refresh),
        DictKindArg::Wubi => build_wubi(file.as_deref(), scheme),
        DictKindArg::English => english::build(file.as_deref()),
    }
}

/// 下载语料 + 调 `pliers-dict` 构建一份词库（`pliers dict build pinyin [--refresh]`）
pub fn build(refresh: bool) -> Result<(), Box<dyn std::error::Error>> {
    let dest = path();
    let corpus = corpus_dir();
    std::fs::create_dir_all(&corpus)?;
    println!("语料目录：{}", corpus.display());
    for name in CORPUS_FILES {
        let file = corpus.join(format!("{name}.dict.yaml"));
        if file.exists() && !refresh {
            continue;
        }
        print!("  下载 {name}.dict.yaml … ");
        std::io::Write::flush(&mut std::io::stdout())?;
        fetch_corpus(name, &file).map_err(|e| {
            format!(
                "{e}\n\
                 语料下不动就挂个代理再试（curl 认 https_proxy），或者从浏览器下好这六个文件\n\
                 放到 {} 里",
                corpus.display()
            )
        })?;
        println!("{} MB", std::fs::metadata(&file)?.len() / 1024 / 1024);
    }

    let importer = importer_binary().ok_or(
        "找不到 pliers-dict（自己构建要它）\n\
         装一个：cargo install pliers-dict\n\
         在仓库里的话：cargo build --release -p pliers-dict，或者直接用：\n\
         \x20 cargo run -p pliers-dict --release -- --rime <语料目录> --out <词库路径>",
    )?;
    println!();
    println!(
        "构建：{} --rime {} --out {}",
        importer.display(),
        corpus.display(),
        dest.display()
    );
    let status = std::process::Command::new(&importer)
        .arg("--rime")
        .arg(&corpus)
        .arg("--out")
        .arg(&dest)
        .status()?;
    if !status.success() {
        return Err(format!("构建失败（退出码 {:?}）", status.code()).into());
    }
    println!();
    describe_path(&dest)?;
    println!();
    println!(
        "{} 构建完成，重启输入法或运行 `pliers reload` 生效",
        ui::good("✓")
    );
    Ok(())
}

/// `pliers dict build wubi <码表.txt>`：用自己的码表构建码表库（`wubi.db`）
pub fn build_wubi(
    table: Option<&str>,
    scheme: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(table) = table else {
        return Err("要给码表文件：pliers dict build wubi <码表.txt>\n\
                    \x20     码表每行是 `词<TAB>码[<TAB>权重]`，比如：\n\
                    \x20       你\tnin\n\
                    \x20       好\tvbg\t200\n\
                    \x20     （码表从哪来：你那套输入法/码表项目里那份 .txt，rime 的码表格式正好是这个）"
            .into());
    };
    let scheme = scheme.map(str::to_string).unwrap_or_else(wubi_scheme_name);
    let dest = wubi_path();
    let importer = importer_binary().ok_or(
        "找不到 pliers-dict（导入码表要它）\n\
         装一个：cargo install pliers-dict\n\
         在仓库里的话：cargo build --release -p pliers-dict",
    )?;
    println!(
        "构建：{} --table {table} --table-scheme {scheme} --out {}",
        importer.display(),
        dest.display()
    );
    let status = std::process::Command::new(&importer)
        .arg("--table")
        .arg(table)
        .arg("--table-scheme")
        .arg(&scheme)
        .arg("--out")
        .arg(&dest)
        .status()?;
    if !status.success() {
        return Err(format!("构建失败（退出码 {:?}）", status.code()).into());
    }
    println!();
    describe_path(&dest)?;
    println!();
    println!(
        "{} 构建完成（请在配置中设置 scheme.kind = \"wubi\"、scheme.name = {scheme:?}）",
        ui::good("✓")
    );
    Ok(())
}

/// `pliers status pinyin`：拼音词库状态
pub fn report() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::load().unwrap_or_default();
    let packs = config.active_pinyin_packs();
    if !packs.is_empty() {
        let names: Vec<String> = packs
            .iter()
            .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_string))
            .collect();
        println!(
            "{}",
            ui::row(
                "拼音词包",
                format!("已启用 {} 个（{}）", names.len(), names.join("、"))
            )
        );
        println!("{}", user_row(&user_path(), None));
        return Ok(());
    }
    let dest = path();
    let user = user_path();
    let how_big = ui::size(&dest).unwrap_or_else(|| "未安装".to_string());
    println!(
        "{}",
        ui::row("拼音词库", format!("{}（{how_big}）", dest.display()))
    );
    if !dest.exists() {
        println!(
            "{}",
            ui::note(
                "未安装词库，请运行 `pliers dict` 安装词包或 `pliers dict build pinyin` 本地构建"
            )
        );
        return Ok(());
    }
    if let Err(e) = contents(&dest, true) {
        println!("{}", ui::row("状态", format!("读取失败：{e}")));
        println!("{}", user_row(&user, None));
    }
    if let Some((legacy, how_big)) = leftover_legacy(&dest) {
        println!(
            "{}",
            ui::note(format!(
                "发现旧版遗留文件 {}（{how_big}），当前已不再使用，可按需清理",
                legacy.display()
            ))
        );
    }
    Ok(())
}

fn leftover_legacy(path: &Path) -> Option<(PathBuf, String)> {
    if !path.exists() || path.file_name()? != "pinyin.db" {
        return None;
    }
    let legacy = path.with_file_name("dict.db");
    Some((legacy.clone(), ui::size(&legacy)?))
}

/// `pliers status wubi`：码表库状态
pub fn wubi_report() -> Result<(), Box<dyn std::error::Error>> {
    let dest = wubi_path();
    let how_big = ui::size(&dest).unwrap_or_else(|| "未安装".to_string());
    println!(
        "{}",
        ui::row("码表库", format!("{}（{how_big}）", dest.display()))
    );
    if !dest.exists() {
        println!(
            "{}",
            ui::note("未安装码表库，构建命令：pliers dict build wubi <码表.txt>")
        );
        return Ok(());
    }
    match contents(&dest, false) {
        Ok(schemes) => {
            let want = wubi_scheme_name();
            if !schemes.iter().any(|(name, _)| name == &want) {
                println!(
                    "{}",
                    ui::note(format!(
                        "里面没有 scheme = {want:?} 的行 —— 构建时的 --table-scheme 和配置里的 scheme.name 得对上"
                    ))
                );
            }
        }
        Err(e) => {
            println!("{}", ui::row("内容", format!("读不了：{e}")));
            println!(
                "{}",
                ui::note(
                    "输入法正开着的话库被它独占着（用的是哪一份看实例那块的「词库」），退掉再看"
                )
            );
        }
    }
    Ok(())
}

pub fn wubi_scheme_name() -> String {
    match Config::load().map(|config| config.scheme) {
        Ok(pliers_engine::SchemeConfig::Wubi { name, .. }) => name,
        _ => "wubi".to_string(),
    }
}

fn describe_path(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    println!("{}", ui::row("大小", ui::size(path).unwrap_or_default()));
    contents(path, true)?;
    Ok(())
}

fn contents(
    path: &Path,
    with_user: bool,
) -> Result<Vec<(String, i64)>, Box<dyn std::error::Error>> {
    let user = user_path();
    let dict = Dict::open(path, &user)?;
    let stats = dict.stats()?;
    println!(
        "{}",
        ui::row(
            "词条",
            format!(
                "{}（单字 {} + 词 {}）",
                stats.words, stats.singles, stats.phrasal
            )
        )
    );
    for (scheme, rows) in &stats.schemes {
        println!("{}", ui::note(format!("{scheme}：{rows} 条")));
    }
    if let Some(source) = dict.meta("source") {
        println!("{}", ui::row("来源", source));
    }
    if let Some(freq) = dict.meta("freq") {
        println!("{}", ui::row("权重", freq));
    }
    if with_user {
        println!(
            "{}",
            user_row(&user, Some((stats.user_words, stats.user_phrases)))
        );
    }
    Ok(stats.schemes)
}

fn user_row(user: &Path, counts: Option<(i64, i64)>) -> String {
    let how_big = ui::size(user).unwrap_or_else(|| "尚未创建".to_string());
    match counts {
        Some((words, phrases)) => ui::row(
            "用户数据",
            format!(
                "选过 {words} 个词，自己拼的句子 {phrases} 条（{}，{how_big}）",
                user.display()
            ),
        ),
        None => ui::row("用户数据", format!("{}（{how_big}）", user.display())),
    }
}

pub fn user_path() -> PathBuf {
    Config::load()
        .map(|config| config.user_path())
        .unwrap_or_else(|_| pliers_engine::config::default_user_path())
}

pub fn path() -> PathBuf {
    Config::load()
        .map(|config| config.dict_path())
        .unwrap_or_else(|_| pliers_engine::config::default_dict_path())
}

pub fn wubi_path() -> PathBuf {
    Config::load()
        .map(|config| config.wubi_path())
        .unwrap_or_else(|_| pliers_engine::config::default_wubi_path())
}

pub fn corpus_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into())).join(".cache")
        });
    base.join("pliers").join("rime-frost")
}

pub fn importer_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PLIERS_DICT_BIN") {
        return Some(PathBuf::from(path));
    }
    if let Ok(exe) = std::env::current_exe() {
        let sibling = exe.with_file_name("pliers-dict");
        if sibling.exists() {
            return Some(sibling);
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("pliers-dict"))
            .find(|path| path.exists())
    })
}
