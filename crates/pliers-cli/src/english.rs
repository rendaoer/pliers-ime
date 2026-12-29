//! 字典的 `english` 那种：英文候选词表，在自己的库 `~/.local/share/pliers/english.db` 里。

use std::path::PathBuf;

use pliers_engine::Config;
use pliers_engine::english::{BUILTIN, parse_list, read_db};

use crate::ui;

/// `pliers status english`：这块字典现在用的是哪份、多大、多少个词
pub fn report() -> Result<(), Box<dyn std::error::Error>> {
    let path = path();
    let how_big = ui::size(&path).unwrap_or_else(|| "未安装".to_string());
    println!(
        "{}",
        ui::row("英文词表", format!("{}（{how_big}）", path.display()))
    );
    if !path.exists() {
        println!(
            "{}",
            ui::note(format!(
                "当前使用内置词表（{} 词），运行 `pliers dict install en-common` 可安装完整词表",
                parse_list(BUILTIN).len()
            ))
        );
        return Ok(());
    }
    match read_db(&path) {
        Ok(words) => println!("{}", ui::row("词数", words.len())),
        Err(e) => println!("{}", ui::row("词数", format!("读取失败：{e}"))),
    }
    println!(
        "{}",
        ui::row(
            "更新方式",
            "pliers dict update en-common / pliers dict build english"
        )
    );
    Ok(())
}

/// `pliers dict build english [词表.txt|目录]`：自己构建一份
pub fn build(source: Option<&str>) -> Result<(), Box<dyn std::error::Error>> {
    let dest = path();
    match source {
        Some(source) => {
            let importer = crate::dict::importer_binary().ok_or(
                "找不到 pliers-dict（从自己的词表构建要它）\n\
                 装一个：cargo install pliers-dict\n\
                 在仓库里的话：cargo build --release -p pliers-dict",
            )?;
            println!(
                "构建：{} --english {source} --out {}",
                importer.display(),
                dest.display()
            );
            let status = std::process::Command::new(&importer)
                .arg("--english")
                .arg(source)
                .arg("--out")
                .arg(&dest)
                .status()?;
            if !status.success() {
                return Err(format!("构建失败（退出码 {:?}）", status.code()).into());
            }
        }
        None => {
            let words = parse_list(BUILTIN);
            println!(
                "正在使用内置词表重建（{} 词）→ {}",
                words.len(),
                dest.display()
            );
            pliers_engine::english::write_db(&dest, &words)?;
        }
    }
    println!();
    report()?;
    println!();
    println!("{} 构建完成，运行 `pliers reload` 生效", ui::good("✓"));
    Ok(())
}

/// `pliers init` 顺带做的事：装一份 `english.db`
pub fn install_if_missing(force: bool) -> Result<(), Box<dyn std::error::Error>> {
    let path = path();
    if path.exists() && !force {
        println!("英文主词表已存在（跳过）：{}", path.display());
        return Ok(());
    }
    if let Err(e) = crate::fetch::install("english", None, None, true) {
        let why = e.to_string();
        println!(
            "  在线下载失败（{}），已写入内置英文词表",
            why.lines().next().unwrap_or("网络不可用")
        );
        let words = parse_list(BUILTIN);
        pliers_engine::english::write_db(&path, &words)?;
        println!(
            "英文主词表已就绪（内置 {} 词）：{}",
            words.len(),
            path.display()
        );
    }
    Ok(())
}

pub fn path() -> PathBuf {
    Config::load()
        .map(|config| config.english_path())
        .unwrap_or_else(|_| pliers_engine::config::default_english_path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 兜底那份是满的() {
        assert!(parse_list(BUILTIN).len() > 20_000);
    }
}
