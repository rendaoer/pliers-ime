//! 内部词库下载器：镜像回退、`.zst` 自动解压、`.sha256` 校验与本地指纹增量更新。
//!
//! 供 `pliers dict` / `pliers init` / `pliers english` 复用，不再暴露独立的顶层 `fetch`/`update` 命令。

use std::path::{Path, PathBuf};

use pliers_engine::Config;

use crate::ui;

/// 一个可以从 Release 拿的底层单文件资产（用于 `en-common` 及 `--url` 场景）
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
        label: "英文主词表（en-common）",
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

fn urls_for(official: &str, explicit: Option<&str>, mirror: &Mirror) -> Vec<String> {
    if let Some(url) = explicit {
        return vec![url.to_string()];
    }
    let official = official.to_string();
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

fn candidate_urls(asset: &Asset, explicit: Option<&str>, mirror: &Mirror) -> Vec<String> {
    urls_for(asset.url, explicit, mirror)
}

/// 装某一个底层资产（`pliers init` / `pliers dict` / `english` 调用）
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

/// 按 `.sha256` 增量更新英文主词表（`en-common`）。返回 `Ok(true)` 表示有更新，`Ok(false)` 表示已是最新。
pub fn update_english(
    mirror: Option<&str>,
    force: bool,
) -> Result<bool, Box<dyn std::error::Error>> {
    let asset = &ASSETS[1];
    let config = Config::load()?;
    let dest = (asset.dest)(&config);
    let explicit = env_url(asset);
    let mirror_arg = mirror
        .map(str::to_string)
        .or_else(|| std::env::var("PLIERS_MIRROR").ok());
    let mirror = parse_mirror(mirror_arg.as_deref())?;
    let urls = candidate_urls(asset, explicit.as_deref(), &mirror);
    if !force
        && dest.is_file()
        && let Some(remote) = remote_sha_any(&urls)
        && is_current(&dest, &remote)
    {
        println!(
            "{} en-common（通用英语主词表）已经是最新的（{}）",
            ui::dim("·"),
            short(&remote)
        );
        return Ok(false);
    }
    fetch_one(asset, explicit.as_deref(), &mirror, &config, true)?;
    Ok(true)
}

/// 按镜像策略把任意单个资产（支持 `.zst` 自动解压与 `.sha256` 校验）下载安装到 `dest`。
pub fn download_url(
    official_url: &str,
    dest: &Path,
    explicit: Option<&str>,
    mirror: Option<&str>,
) -> Result<(), String> {
    let _ = download_url_if_changed(official_url, dest, explicit, mirror, true)?;
    Ok(())
}

/// 下载并校验单个资产；当 `force == false` 且本地已有该文件且 `.sha256` 指纹一致时跳过下载。
///
/// 返回 `Ok(true)` 表示执行了下载并写入新文件；`Ok(false)` 表示指纹一致无需更新。
pub fn download_url_if_changed(
    official_url: &str,
    dest: &Path,
    explicit: Option<&str>,
    mirror: Option<&str>,
    force: bool,
) -> Result<bool, String> {
    let mirror_arg = mirror
        .map(str::to_string)
        .or_else(|| std::env::var("PLIERS_MIRROR").ok());
    let mirror = parse_mirror(mirror_arg.as_deref())?;
    let urls = urls_for(official_url, explicit, &mirror);
    let sha = remote_sha_any(&urls);
    if !force
        && dest.is_file()
        && let Some(remote) = sha.as_deref()
        && is_current(dest, remote)
    {
        return Ok(false);
    }
    let mut last_error = String::new();
    for url in &urls {
        match pliers_engine::fetch::install_checked(url, dest, sha.as_deref()) {
            Ok(()) => {
                if let Some(sha) = &sha {
                    write_marker(dest, sha);
                }
                return Ok(true);
            }
            Err(e) => {
                last_error = e;
            }
        }
    }
    Err(last_error)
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
        println!("  想更新请用：pliers dict update");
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
         \x20 换个镜像：pliers dict install --mirror ghproxy\n\
         \x20 拼音词库也可以自己构建：pliers dict build pinyin（要 pliers-dict）\n\
         \x20 英文词表没装的话输入法会用二进制里那份兜底\n\
         手动下载后放到：{}",
        urls.len(),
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

pub fn short(sha: &str) -> String {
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
