//! 五笔/郑码等码表词库与英文词表导入。

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Instant;

use pliers_engine::dict::create_schema;
use rusqlite::Connection;

use crate::{checkpoint, fresh_output, now, seed_syllables};

/// 导码表（五笔/郑码/仓颉）→ **自己的一个库**（默认 `wubi.db`）。
///
/// 跟拼音词库分开是故意的：码是另一套东西，各建各的、各换各的 —— 重导（或下载一份新的）
/// 拼音词库不会把五笔一起抹掉，反过来也一样。
///
/// 结构跟拼音词库**一样**（word / syllable / meta 三张表，行里的 `scheme` 是码表名），
/// 所以两边共用同一套读写代码 —— 音节表那 412 行码表用不着，但填上它两边才同构
pub(crate) fn import_code_table(
    table: &Path,
    scheme: &str,
    out: &Path,
    started: Instant,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("码表     ：{}（scheme = {scheme}）", table.display());
    println!("输出     ：{}", out.display());
    println!();

    fresh_output(out)?;

    let conn = Connection::open(out)?;
    create_schema(&conn)?;

    let (rows, singles) = import_table(&conn, table, scheme)?;
    if rows == 0 {
        return Err(format!(
            "码表里一行都没读到：{}\n每行是 `词<TAB>码[<TAB>权重]`（权重可省）",
            table.display()
        )
        .into());
    }

    let syllables: Vec<&str> = pliers_engine::SYLLABLES.split_whitespace().collect();
    seed_syllables(&conn, &syllables)?;

    for (key, value) in [
        ("source", format!("码表 {}", table.display())),
        ("scheme", scheme.to_string()),
        ("imported_at", now()),
        ("words", rows.to_string()),
        ("singles", singles.to_string()),
        // `pliers status` 直接读这份小抄（100 万行的库 count(*) 要 4 秒）
        ("schemes", format!("{scheme}={rows}")),
    ] {
        conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            rusqlite::params![key, value],
        )?;
    }

    let size = std::fs::metadata(out)?.len();
    println!(
        "码表 {scheme}：{rows} 条，库 {} MB，总共 {:.0}s",
        size / 1024 / 1024,
        started.elapsed().as_secs_f32()
    );

    checkpoint(&conn, out)?;

    println!("搞定：{}", out.display());
    Ok(())
}

/// 读 `--english` 给的词表（文件或目录），去重保序。
///
/// 解析规则跟引擎那边共用一份（`pliers_engine::english::parse_list`）：一行一个词，
/// `#` 注释，只留纯小写字母、长度 ≥ 2；`词 频次` 这种两列的也认（只看第一列，顺序即优先级）
pub(crate) fn read_english_lists(
    sources: &[PathBuf],
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut words: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for source in sources {
        let files = if source.is_dir() {
            let mut files: Vec<PathBuf> = std::fs::read_dir(source)?
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.extension().is_some_and(|ext| ext == "txt"))
                .collect();
            files.sort();
            files
        } else {
            vec![source.clone()]
        };
        for file in files {
            let text = std::fs::read_to_string(&file)
                .map_err(|e| format!("读不了 {}：{e}", file.display()))?;
            for word in pliers_engine::english::parse_list(&text) {
                if seen.insert(word.clone()) {
                    words.push(word);
                }
            }
        }
    }
    if words.is_empty() {
        return Err("词表是空的（一行一个词，`#` 注释）".into());
    }
    Ok(words)
}

/// 导一张码表，返回 `(总行数, 单字行数)` —— 单字行数是给 `pliers status` 报数用的，
/// 顺便写进 meta，免得每次报数都去扫全表
pub(crate) fn import_table(
    conn: &Connection,
    path: &Path,
    scheme: &str,
) -> Result<(usize, usize), Box<dyn std::error::Error>> {
    let mut stmt = conn.prepare(
        "INSERT OR IGNORE INTO word (scheme, code, text, weight) VALUES (?1, ?2, ?3, ?4)",
    )?;
    conn.execute("BEGIN", ())?;
    let mut rows = 0usize;
    let mut singles = 0usize;
    for line in BufReader::new(File::open(path)?).lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split('\t');
        let (Some(text), Some(code)) = (parts.next(), parts.next()) else {
            continue;
        };
        let text = text.trim();
        let weight: i64 = parts
            .next()
            .and_then(|w| w.trim().parse().ok())
            .unwrap_or(1);
        let inserted = stmt.execute(rusqlite::params![scheme, code.trim(), text, weight])?;
        if inserted > 0 {
            rows += 1;
            if text.chars().count() == 1 {
                singles += 1;
            }
        }
    }
    drop(stmt);
    conn.execute("COMMIT", ())?;
    Ok((rows, singles))
}
