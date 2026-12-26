//! `pliers fetch ...` / `pliers update [种类]`：从 GitHub Release 下载预构建词库。

use std::path::{Path, PathBuf};

use pliers_engine::Config;

use crate::args::{FlagSpec, Parsed};
use crate::{help, ui, wizard};

/// 一个可以从 Release 拿的资产
#[derive(Debug)]
struct Asset {
    name: &'static str,
    label: &'static str,
    url: &'static str,
    url_env: &'static str,
    url_env_legacy: Option<&'static str>,
    dest: fn(&Config) -> PathBuf,
}

const ASSETS: &[Asset] = &[
    Asset {
        name: "pinyin",
        label: "拼音词库（pinyin）",
        url: "https://github.com/rendaoer/pliers-ime/releases/latest/download/pinyin.db.zst",
        url_env: "PLIERS_PINYIN_URL",
        url_env_legacy: Some("PLIERS_DICT_URL"),
        dest: |config| config.dict_path(),
    },
    Asset {
        name: "english",
        label: "英文词表（english）",
        url: "https://github.com/rendaoer/pliers-ime/releases/latest/download/english.db.zst",
        url_env: "PLIERS_ENGLISH_URL",
        url_env_legacy: None,
        dest: |config| config.english_path(),
    },
];

const MIRRORS: &[(&str, &str)] = &[
    ("gh-proxy", "https://gh-proxy.com/"),
    ("ghproxy", "https://ghproxy.net/"),
];

enum Mirror {
    Auto,
    Official,
    Prefix(String),
}

fn parse_mirror(value: Option<&str>) -> Result<Mirror, String> {
    match value.map(str::trim) {
        None | Some("") | Some("auto") => Ok(Mirror::Auto),
        Some("official" | "none" | "off") => Ok(Mirror::Official),
        Some(name) => {
            if let Some((_, prefix)) = MIRRORS.iter().find(|(known, _)| *known == name) {
                return Ok(Mirror::Prefix((*prefix).to_string()));
            }
            if name.contains("://") {
                let mut prefix = name.to_string();
                if !prefix.ends_with('/') {
                    prefix.push('/');
                }
                return Ok(Mirror::Prefix(prefix));
            }
            Err(format!(
                "不认识的镜像 {name:?}（可以写这些）：\n\
                 \x20     ghproxy / gh-proxy   内置的加速镜像\n\
                 \x20     auto                直连优先、失败再试镜像（默认）\n\
                 \x20     official            只用 GitHub\n\
                 \x20     https://…/          你自己的加速前缀（后面直接拼 GitHub 地址）"
            ))
        }
    }
}

fn candidate_urls(asset: &Asset, explicit: Option<&str>, mirror: &Mirror) -> Vec<String> {
    if let Some(url) = explicit {
        return vec![url.to_string()];
    }
    let official = asset.url.to_string();
    match mirror {
        Mirror::Official => vec![official],
        Mirror::Prefix(prefix) => vec![format!("{prefix}{official}"), official],
        Mirror::Auto => {
            let mut urls = vec![official.clone()];
            urls.extend(
                MIRRORS
                    .iter()
                    .map(|(_, prefix)| format!("{prefix}{official}")),
            );
            urls
        }
    }
}

fn targets(what: &str) -> Result<Vec<&'static Asset>, String> {
    Ok(match what {
        "pinyin" => vec![&ASSETS[0]],
        "english" => vec![&ASSETS[1]],
        "" | "all" => ASSETS.iter().collect(),
        "dict" => {
            return Err(
                "`dict` 是总概念（一套字典里按方案分 pinyin / english），不是种类 ——\n\
                 \x20     整套下载写 all：pliers fetch all"
                    .to_string(),
            );
        }
        "wubi" => {
            return Err(
                "五笔这类码表**没有**预构建的资产 —— 各家的码不一样（86 / 98 / 新世纪 / 极点…），\n\
                 \x20     许可也各不相同。它有自己的库（wubi.db），用自己的码表建一份就行：\n\
                 \x20     pliers build wubi <码表.txt>        # 每行 `词<TAB>码[<TAB>权重]`\n\
                 \x20     （拼音词库不受影响：那是另一个文件 pinyin.db）"
                    .to_string(),
            );
        }
        other => {
            let guess = ui::suggest(other, &["pinyin", "english", "all"], 2)
                .map(|s| format!("，你是不是想输 `{s}`"))
                .unwrap_or_default();
            return Err(format!(
                "不认识的种类 {other:?}{guess}（fetch 收这些）：\n\
                 \x20     pinyin   拼音词库（pinyin.db，27 MB）\n\
                 \x20     english  英文词表（english.db，约 500 KB）\n\
                 \x20     all      两个预构建的都要（也可以不写）\n\
                 \x20 想「哪个不是最新就更新哪个」用：pliers update\n\
                 \x20 五笔码表没有资产可下，用 pliers build wubi <码表.txt> 自己建"
            ));
        }
    })
}

/// `pliers fetch [pinyin|english|all] [--force] [--mirror ...] [--url ...]`
pub fn command(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    const SPECS: &[FlagSpec] = &[
        FlagSpec::switch("force", Some('f')),
        FlagSpec::value("url", Some('u')),
        FlagSpec::value("mirror", Some('m')),
    ];
    let parsed = Parsed::parse(args, SPECS, "fetch")?;
    if parsed.help {
        print!("{}", help::subcommand("fetch"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "fetch")?;

    let mut kind = parsed.kind().to_string();
    if kind.is_empty() && wizard::interactive() && parsed.value("url").is_none() {
        let options = [
            ("pinyin", "拼音词库（27 MB）"),
            ("english", "英文词表（约 500 KB）"),
            ("all", "两个都要"),
        ];
        let index = wizard::choose("下载哪一种？", &options, 2)?.ok_or_else(wizard::cancelled)?;
        kind = options[index].0.to_string();
    }

    let url = parsed.value("url").map(str::to_string);
    let force = parsed.has("force");
    let mirror_arg = parsed
        .value("mirror")
        .map(str::to_string)
        .or_else(|| std::env::var("PLIERS_MIRROR").ok());
    let mirror = parse_mirror(mirror_arg.as_deref())?;
    let assets = targets(&kind)?;
    if url.is_some() && assets.len() > 1 {
        return Err(
            "`--url` 一次只能配一个种类（两个资产的地址本来就不一样）：\n\
             \x20     pliers fetch pinyin --url 地址\n\
             \x20     pliers fetch english --url 地址"
                .into(),
        );
    }
    let config = Config::load()?;
    let mut failed = false;
    for asset in assets {
        let explicit = url.clone().or_else(|| env_url(asset));
        if let Err(e) = fetch_one(asset, explicit.as_deref(), &mirror, &config, force) {
            eprintln!("pliers: {}没装上：{e}", asset.label);
            failed = true;
        }
    }
    if failed {
        return Err("有资产没装上（上面写了原因）".into());
    }
    println!();
    println!("搞定 —— 起着的实例 `pliers reload` 就会用上新的（数据是启动时读的）");
    Ok(())
}

/// 装某一个种类（`pliers init` / `doctor` 等调用方用）
pub fn install(
    name: &str,
    url: Option<&str>,
    mirror: Option<&str>,
    force: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let asset = ASSETS
        .iter()
        .find(|asset| asset.name == name)
        .ok_or_else(|| format!("没有这个种类：{name}"))?;
    let url = url.map(str::to_string).or_else(|| env_url(asset));
    let mirror_arg = mirror
        .map(str::to_string)
        .or_else(|| std::env::var("PLIERS_MIRROR").ok());
    let mirror = parse_mirror(mirror_arg.as_deref())?;
    let config = Config::load()?;
    fetch_one(asset, url.as_deref(), &mirror, &config, force)
}

/// 按镜像策略把任意单个资产（支持 `.zst` 自动解压与 `.sha256` 校验）下载安装到 `dest`。
pub fn download_url(
    official_url: &str,
    dest: &Path,
    explicit: Option<&str>,
    mirror: Option<&str>,
) -> Result<(), String> {
    let mirror_arg = mirror
        .map(str::to_string)
        .or_else(|| std::env::var("PLIERS_MIRROR").ok());
    let mirror = parse_mirror(mirror_arg.as_deref())?;
    let urls = if let Some(url) = explicit {
        vec![url.to_string()]
    } else {
        match &mirror {
            Mirror::Official => vec![official_url.to_string()],
            Mirror::Prefix(prefix) => {
                vec![format!("{prefix}{official_url}"), official_url.to_string()]
            }
            Mirror::Auto => {
                let mut list = vec![official_url.to_string()];
                list.extend(
                    MIRRORS
                        .iter()
                        .map(|(_, prefix)| format!("{prefix}{official_url}")),
                );
                list
            }
        }
    };
    let sha = remote_sha_any(&urls);
    let mut last_error = String::new();
    for url in &urls {
        match pliers_engine::fetch::install_checked(url, dest, sha.as_deref()) {
            Ok(()) => {
                if let Some(sha) = &sha {
                    write_marker(dest, sha);
                }
                return Ok(());
            }
            Err(e) => {
                last_error = e;
            }
        }
    }
    Err(last_error)
}

/// `pliers update [pinyin|english|all] [--force] [--mirror ...]`
pub fn update(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    const SPECS: &[FlagSpec] = &[
        FlagSpec::switch("force", Some('f')),
        FlagSpec::value("mirror", Some('m')),
    ];
    let parsed = Parsed::parse(args, SPECS, "update")?;
    if parsed.help {
        print!("{}", help::subcommand("update"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "update")?;

    let force = parsed.has("force");
    let mirror_arg = parsed
        .value("mirror")
        .map(str::to_string)
        .or_else(|| std::env::var("PLIERS_MIRROR").ok());
    let mirror = parse_mirror(mirror_arg.as_deref())?;
    let assets = targets(parsed.kind())?;
    let config = Config::load()?;
    println!("看看 Release 上是什么版本…");
    let mut changed = 0;
    for asset in assets {
        let dest = (asset.dest)(&config);
        let explicit = env_url(asset);
        let urls = candidate_urls(asset, explicit.as_deref(), &mirror);
        let remote = match remote_sha_any(&urls) {
            Some(sha) => sha,
            None => {
                println!(
                    "  {}：拿不到 Release 上的指纹（离线？），直接下载试试",
                    asset.label
                );
                fetch_one(asset, explicit.as_deref(), &mirror, &config, true)?;
                changed += 1;
                continue;
            }
        };
        if !force && is_current(&dest, &remote) {
            println!("  {}：已经是最新的（{}）", asset.label, short(&remote));
            continue;
        }
        fetch_one(asset, explicit.as_deref(), &mirror, &config, true)?;
        changed += 1;
    }
    println!();
    if changed == 0 {
        println!("都是最新的，没动它们");
    } else {
        println!("更新了 {changed} 个 —— 起着的实例 `pliers reload` 就会用上");
    }
    Ok(())
}

fn env_url(asset: &Asset) -> Option<String> {
    std::env::var(asset.url_env).ok().or_else(|| {
        asset
            .url_env_legacy
            .and_then(|name| std::env::var(name).ok())
    })
}

fn fetch_one(
    asset: &Asset,
    explicit: Option<&str>,
    mirror: &Mirror,
    config: &Config,
    force: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let dest = (asset.dest)(config);
    if dest.exists() && !force {
        println!("{}：{}（已有，没动它）", asset.label, dest.display());
        println!("  想覆盖加 --force，或者用 pliers update");
        return Ok(());
    }
    let urls = candidate_urls(asset, explicit, mirror);
    println!("{}：", asset.label);
    println!("  目标：{}", dest.display());
    if urls.len() > 1 && asset.name == "pinyin" {
        println!("  （直连慢会自动换镜像；想直接走镜像加 --mirror ghproxy，断了重跑会接着下）");
    }
    let sha = remote_sha_any(&urls);
    if sha.is_none() && urls.iter().any(|url| url.starts_with("http")) {
        eprintln!("pliers: 拿不到 Release 上的 .sha256，这次没法校验下载内容");
    }

    let mut last_error = String::new();
    for (index, url) in urls.iter().enumerate() {
        if urls.len() > 1 {
            println!("  源 {}：{url}", index + 1);
        } else {
            println!("  地址：{url}");
        }
        match pliers_engine::fetch::install_checked(url, &dest, sha.as_deref()) {
            Ok(()) => {
                if let Some(sha) = &sha {
                    write_marker(&dest, sha);
                }
                println!("  {} 装好了（{}）", asset.label, describe(&dest));
                return Ok(());
            }
            Err(e) => {
                let first = e.lines().next().unwrap_or("下载失败");
                if urls.len() > 1 {
                    println!("  这个源不行：{first}");
                }
                last_error = e;
            }
        }
    }
    Err(format!(
        "{last_error}\n\n\
         所有下载源都试过了（{} 个）。可以：\n\
         \x20 换个镜像：pliers fetch {} --mirror ghproxy\n\
         \x20 或者用自己的地址：pliers fetch {} --url <地址>\n\
         \x20 拼音词库也可以自己构建：pliers build pinyin（要 pliers-dict）\n\
         \x20 英文词表没装的话输入法会用二进制里那份兜底\n\
         手动下载后放到：{}",
        urls.len(),
        asset.name,
        asset.name,
        dest.display()
    )
    .into())
}

fn is_current(dest: &Path, remote: &str) -> bool {
    matches!(read_marker(dest), Some(local) if local.trim() == remote.trim())
}

fn remote_sha_any(urls: &[String]) -> Option<String> {
    urls.iter().find_map(|url| remote_sha_of(url))
}

fn remote_sha_of(url: &str) -> Option<String> {
    let tmp = std::env::temp_dir().join(format!("pliers-sha-{}", std::process::id()));
    pliers_engine::fetch::download_quiet(&format!("{url}.sha256"), &tmp).ok()?;
    let text = std::fs::read_to_string(&tmp).ok()?;
    let _ = std::fs::remove_file(&tmp);
    parse_sha(&text)
}

fn parse_sha(text: &str) -> Option<String> {
    let line = text.lines().next()?.trim();
    let sha = line.split_whitespace().next()?.trim();
    (!sha.is_empty()).then(|| sha.to_string())
}

fn marker_path(dest: &Path) -> PathBuf {
    PathBuf::from(format!("{}.asset-sha256", dest.display()))
}

fn write_marker(dest: &Path, sha: &str) {
    let _ = std::fs::write(marker_path(dest), format!("{sha}\n"));
}

fn read_marker(dest: &Path) -> Option<String> {
    std::fs::read_to_string(marker_path(dest)).ok()
}

fn describe(path: &Path) -> String {
    ui::size(path).unwrap_or_else(|| "？".to_string())
}

fn short(sha: &str) -> String {
    sha.chars().take(12).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 认得出_sha256_文件的两种写法() {
        assert_eq!(
            parse_sha(
                "0bd9c79a8a617a69986076979ca33407898486a8aeca077953bf70fa056da1cf  pinyin.db.zst\n"
            ),
            Some("0bd9c79a8a617a69986076979ca33407898486a8aeca077953bf70fa056da1cf".to_string())
        );
        assert_eq!(parse_sha("abc123\n"), Some("abc123".to_string()));
        assert_eq!(parse_sha(""), None);
    }

    #[test]
    fn 小抄一样就算是最新的() {
        let dest = std::env::temp_dir().join(format!("pliers-marker-{}", std::process::id()));
        let _ = std::fs::remove_file(marker_path(&dest));
        assert!(!is_current(&dest, "abc"), "没小抄 = 不知道，得当旧的处理");
        write_marker(&dest, "abc");
        assert!(is_current(&dest, "abc"));
        assert!(!is_current(&dest, "def"), "指纹不一样就是要更新");
        let _ = std::fs::remove_file(marker_path(&dest));
    }

    #[test]
    fn 字典的几种各对应哪个资产() {
        assert_eq!(ASSETS.len(), 2);
        assert_eq!(ASSETS[0].name, "pinyin");
        assert_eq!(ASSETS[1].name, "english");
        assert_eq!(targets("pinyin").unwrap().len(), 1);
        assert_eq!(targets("english").unwrap().len(), 1);
        for what in ["", "all"] {
            assert_eq!(targets(what).unwrap().len(), 2, "{what:?}");
        }
        let message = targets("dict").unwrap_err();
        assert!(message.contains("pliers fetch all"), "{message}");
        let message = targets("wubi").unwrap_err();
        assert!(message.contains("pliers build wubi"), "{message}");
        assert!(message.contains("wubi.db"), "{message}");
        let message = targets("pinying").unwrap_err();
        assert!(message.contains("pinyin"), "{message}");
        assert!(message.contains("english"), "{message}");
        for asset in ASSETS {
            assert!(asset.url.starts_with("https://"), "{}", asset.url);
            assert!(asset.url.ends_with(".zst"), "{}", asset.url);
        }
    }

    #[test]
    fn 镜像几种写法() {
        assert!(matches!(parse_mirror(None), Ok(Mirror::Auto)));
        assert!(matches!(parse_mirror(Some("auto")), Ok(Mirror::Auto)));
        assert!(matches!(
            parse_mirror(Some("official")),
            Ok(Mirror::Official)
        ));
        let Mirror::Prefix(prefix) = parse_mirror(Some("ghproxy")).unwrap() else {
            panic!("点名的镜像该是 Prefix");
        };
        assert_eq!(prefix, "https://ghproxy.net/");
        let Mirror::Prefix(prefix) = parse_mirror(Some("https://my.mirror")).unwrap() else {
            panic!("自定义前缀该是 Prefix");
        };
        assert_eq!(prefix, "https://my.mirror/");
        assert!(parse_mirror(Some("不认识")).is_err());
    }

    #[test]
    fn 直连优先_失败再试镜像() {
        let urls = candidate_urls(&ASSETS[0], None, &Mirror::Auto);
        assert_eq!(urls[0], ASSETS[0].url);
        assert!(urls.len() > 1, "默认要带镜像兜底");
        assert!(urls[1].starts_with("https://gh-proxy.com/"), "{urls:?}");
        let urls = candidate_urls(&ASSETS[0], Some("file:///tmp/a.db"), &Mirror::Auto);
        assert_eq!(urls, vec!["file:///tmp/a.db".to_string()]);
        let urls = candidate_urls(
            &ASSETS[0],
            None,
            &Mirror::Prefix("https://my.mirror/".to_string()),
        );
        assert_eq!(urls[0], format!("https://my.mirror/{}", ASSETS[0].url));
        assert_eq!(urls[1], ASSETS[0].url);
        let urls = candidate_urls(&ASSETS[1], None, &Mirror::Official);
        assert_eq!(urls, vec![ASSETS[1].url.to_string()]);
    }
}
