//! 内置下载、断点续传、`.zst` 流式解压与 SHA-256 校验（基于 `ureq` + `ruzstd` + `ring`）。
//!
//! 彻底不依赖宿主机安装 `curl` / `wget` / `zstd` / `sha256sum` 等外部命令；
//! 下载先写入 `<目标>.part`，校验与解压完成后再原子改名，断网不破坏现有词库。

use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, BufWriter, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ring::digest::{Context, SHA256};

const USER_AGENT: &str = concat!("pliers-ime/", env!("CARGO_PKG_VERSION"));

fn build_agent(total_timeout_secs: u64) -> ureq::Agent {
    // 选用 ring provider 避免引入 aws-lc-sys + cmake 构建依赖
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(total_timeout_secs)))
        .max_redirects(10)
        .http_status_as_error(false)
        .build();
    ureq::Agent::new_with_config(config)
}

/// 发起一次轻量的 HTTP GET 并返回 UTF-8 文本（用于查询 Release 元数据等）
pub fn get_text(url: &str) -> Result<String, String> {
    if let Some(local) = local_path(url) {
        return std::fs::read_to_string(&local)
            .map_err(|e| format!("读不了 {}：{e}", local.display()));
    }
    let agent = build_agent(30);
    let mut resp = agent
        .get(url)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| format!("请求失败（{url}）：{e}"))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}（{url}）"));
    }
    resp.body_mut()
        .read_to_string()
        .map_err(|e| format!("读取响应失败（{url}）：{e}"))
}

/// 把 `url` 下载到 `dest`（父目录自动建；支持 `file://` 与本地路径复制，以及 HTTP Range 断点续传）。
pub fn download(url: &str, dest: &Path) -> Result<(), String> {
    fetch(url, dest, false)
}

/// 跟 [`download`] 一样，但不输出进度条（适合 `.sha256` 等小文件）。
pub fn download_quiet(url: &str, dest: &Path) -> Result<(), String> {
    fetch(url, dest, true)
}

fn fetch(url: &str, dest: &Path, quiet: bool) -> Result<(), String> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建不了目录 {}：{e}", dir.display()))?;
    }
    if let Some(local) = local_path(url) {
        std::fs::copy(&local, dest)
            .map_err(|e| format!("拷不了 {} → {}：{e}", local.display(), dest.display()))?;
        return Ok(());
    }

    let agent = build_agent(600);
    let mut last_err = String::new();

    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(2));
        }
        let existing = dest.metadata().map(|m| m.len()).unwrap_or(0);
        let mut req = agent.get(url).header("User-Agent", USER_AGENT);
        if existing > 0 {
            req = req.header("Range", format!("bytes={existing}-"));
        }

        let resp = match req.call() {
            Ok(r) => r,
            Err(e) => {
                last_err = format!("下载失败：{e}");
                continue;
            }
        };

        let status = resp.status().as_u16();
        // 416 Range Not Satisfiable：本地半截文件比远端大或远端不认 Range，删掉重下
        if status == 416 && existing > 0 {
            let _ = std::fs::remove_file(dest);
            last_err = "远端不支持续传，正在重下".to_string();
            continue;
        }
        if status != 200 && status != 206 {
            last_err = format!("HTTP {status}（{url}）");
            if (400..500).contains(&status) && status != 429 {
                return Err(last_err);
            }
            continue;
        }

        let resuming = status == 206 && existing > 0;
        let content_len = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());
        let total = content_len.map(|n| if resuming { existing + n } else { n });

        let file = if resuming {
            OpenOptions::new()
                .append(true)
                .open(dest)
                .map_err(|e| format!("打不开续传文件 {}：{e}", dest.display()))?
        } else {
            File::create(dest).map_err(|e| format!("建不了文件 {}：{e}", dest.display()))?
        };

        let mut writer = BufWriter::new(file);
        let mut reader = resp.into_body().into_reader();
        let mut downloaded = if resuming { existing } else { 0 };
        let show_progress = !quiet && io::stderr().is_terminal();
        let mut last_tick = Instant::now();
        let mut buf = [0u8; 64 * 1024];

        let mut io_err = None;
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(e) = writer.write_all(&buf[..n]) {
                        io_err = Some(format!("写入文件失败：{e}"));
                        break;
                    }
                    downloaded += n as u64;
                    if show_progress && last_tick.elapsed() >= Duration::from_millis(120) {
                        print_progress(downloaded, total);
                        last_tick = Instant::now();
                    }
                }
                Err(e) => {
                    io_err = Some(format!("读取网络流失败：{e}"));
                    break;
                }
            }
        }
        let _ = writer.flush();
        if show_progress {
            eprint!("\r\x1b[K");
            let _ = io::stderr().flush();
        }

        if let Some(err) = io_err {
            last_err = err;
            continue;
        }
        if let Some(expected_total) = total
            && downloaded < expected_total
        {
            last_err = format!("下载未完整（已收 {downloaded} / {expected_total} 字节）");
            continue;
        }
        return Ok(());
    }

    Err(if last_err.is_empty() {
        format!("下载失败（{url}）")
    } else {
        last_err
    })
}

fn print_progress(done: u64, total: Option<u64>) {
    let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
    match total {
        Some(t) if t > 0 => {
            let pct = (done as f64 / t as f64 * 100.0).min(100.0);
            eprint!(
                "\r\x1b[K  下载中：{:.1} / {:.1} MB ({:.0}%)",
                mb(done),
                mb(t),
                pct
            );
        }
        _ => {
            eprint!("\r\x1b[K  下载中：{:.1} MB", mb(done));
        }
    }
    let _ = io::stderr().flush();
}

/// 下载 `url` 并装到 `dest`。`.zst` 会自动流式解压。
pub fn install(url: &str, dest: &Path) -> Result<(), String> {
    install_checked(url, dest, None)
}

/// 下载 `url`，校验 SHA-256（若提供），必要时解压 `.zst`，最后原子替换 `dest`。
pub fn install_checked(url: &str, dest: &Path, sha256: Option<&str>) -> Result<(), String> {
    let part = suffix(dest, ".part");
    download(url, &part)?;
    if let Some(expected) = sha256.map(str::trim).filter(|sha| !sha.is_empty()) {
        let actual = sha256_of(&part)?;
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = std::fs::remove_file(&part);
            let short = |sha: &str| sha.chars().take(16).collect::<String>();
            return Err(format!(
                "校验不过：下载到的指纹是 {}，Release 上是 {}\n\
                 可能是下坏了，也可能是镜像换了包 —— 再试一次，或者用 --url 换个源",
                short(&actual),
                short(expected)
            ));
        }
    }
    if url.ends_with(".zst") {
        let unpacked = suffix(dest, ".unpacked");
        decompress_zstd(&part, &unpacked)?;
        let _ = std::fs::remove_file(&part);
        std::fs::rename(&unpacked, dest)
            .map_err(|e| format!("装不了 {} → {}：{e}", unpacked.display(), dest.display()))?;
    } else {
        std::fs::rename(&part, dest)
            .map_err(|e| format!("装不了 {} → {}：{e}", part.display(), dest.display()))?;
    }
    Ok(())
}

/// 流式计算文件 SHA-256，返回小写十六进制指纹
pub fn sha256_of(path: &Path) -> Result<String, String> {
    let mut file =
        File::open(path).map_err(|e| format!("打不开校验文件 {}：{e}", path.display()))?;
    let mut hasher = Context::new(&SHA256);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取校验文件失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finish();
    let mut hex = String::with_capacity(64);
    for byte in digest.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}

/// 使用纯 Rust `ruzstd` 流式解压 `.zst` 文件（不依赖外部 `zstd` 命令或系统 `libzstd`）
pub fn decompress_zstd(src: &Path, dest: &Path) -> Result<(), String> {
    let input = File::open(src).map_err(|e| format!("打不开压缩包 {}：{e}", src.display()))?;
    let output =
        File::create(dest).map_err(|e| format!("创建解压目标 {} 失败：{e}", dest.display()))?;
    let reader = BufReader::new(input);
    let mut writer = BufWriter::new(output);
    let mut decoder = ruzstd::decoding::StreamingDecoder::new(reader)
        .map_err(|e| format!("zstd 解压失败（{}）：{e}", src.display()))?;
    io::copy(&mut decoder, &mut writer)
        .map_err(|e| format!("zstd 解压失败（{}）：{e}", src.display()))?;
    writer
        .flush()
        .map_err(|e| format!("写入解压结果失败：{e}"))?;
    Ok(())
}

fn local_path(url: &str) -> Option<PathBuf> {
    if let Some(rest) = url.strip_prefix("file://") {
        return Some(PathBuf::from(rest));
    }
    (!url.contains("://")).then(|| PathBuf::from(url))
}

fn suffix(path: &Path, extra: &str) -> PathBuf {
    PathBuf::from(format!("{}{extra}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 文件指纹符合空文件和跨缓冲区的标准测试向量() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        assert_eq!(
            sha256_of(file.path()).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        // 一百万个 a 覆盖多次读取和最后一个不满 64 KiB 的块。
        for _ in 0..1000 {
            file.write_all(&[b'a'; 1000]).unwrap();
        }
        assert_eq!(
            sha256_of(file.path()).unwrap(),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn 本地路径两种写法都认() {
        assert_eq!(
            local_path("file:///tmp/a.db"),
            Some(PathBuf::from("/tmp/a.db"))
        );
        assert_eq!(
            local_path("./pinyin.db"),
            Some(PathBuf::from("./pinyin.db"))
        );
        assert_eq!(local_path("https://example.com/a.db"), None);
    }

    #[test]
    fn 装本地文件是原子的() {
        let dir = std::env::temp_dir().join("pliers-fetch-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("来源.db");
        std::fs::write(&src, b"hello").unwrap();
        let dest = dir.join("装好.db");

        install(&format!("file://{}", src.display()), &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello");
        assert!(!suffix(&dest, ".part").exists());
        assert!(!suffix(&dest, ".unpacked").exists());

        std::fs::write(&src, b"world").unwrap();
        install(&format!("file://{}", src.display()), &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"world");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 下不到就报错且不碰目标文件() {
        let dir = std::env::temp_dir().join("pliers-fetch-test-missing");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("装好.db");
        std::fs::write(&dest, b"old").unwrap();

        let err = install("file:///nonexistent/根本没有这个文件.db", &dest).unwrap_err();
        assert!(err.contains("拷不了"), "{err}");
        assert_eq!(std::fs::read(&dest).unwrap(), b"old", "旧文件不能被弄坏");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 指纹不对就不装_且支持内置_zst_解压() {
        let dir = std::env::temp_dir().join("pliers-fetch-test-sha-zst");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("sample.db.zst");
        let payload = b"pliers pure rust zstd payload test";
        let compressed = ruzstd::encoding::compress_to_vec(
            &payload[..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        std::fs::write(&src, &compressed).unwrap();
        let dest = dir.join("sample.db");
        std::fs::write(&dest, b"old").unwrap();

        let real = sha256_of(&src).unwrap();
        let err = install_checked(
            &format!("file://{}", src.display()),
            &dest,
            Some("0000000000000000000000000000000000000000000000000000000000000000"),
        )
        .unwrap_err();
        assert!(err.contains("校验不过"), "{err}");
        assert_eq!(std::fs::read(&dest).unwrap(), b"old");
        assert!(!suffix(&dest, ".part").exists());

        install_checked(
            &format!("file://{}", src.display()),
            &dest,
            Some(&real.to_uppercase()),
        )
        .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
