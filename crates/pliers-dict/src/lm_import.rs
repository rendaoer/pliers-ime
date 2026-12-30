//! 统计语言模型（Bigram LM）导入：
//!
//! * `--arpa <lm_sc.arpa>`：流式读取标准 ARPA 文本模型（如 fcitx5/libime 的 `lm_sc.arpa`）的
//!   `\2-grams:` 段，将 `log10(P(next | prev))` 归一化到 pliers Viterbi 的 `[0.5, 4.0]` 标度，
//!   按阈值与数量上限裁剪后写入只读 SQLite `bigram(prev, next, score)` 表。
//! * `--bigram <file.tsv>`：导入自定义制表符分隔词对表（每行 `前词<TAB>后词<TAB>分值`）。

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::Instant;

use pliers_engine::dict::create_bigram_schema;
use rusqlite::Connection;

use crate::{BATCH, checkpoint, fresh_output, now};

/// 默认 ARPA 2-gram 最低 log10 概率阈值（低于此值的极长尾搭配直接丢弃）
pub(crate) const DEFAULT_MIN_LOG10: f64 = -4.6;
/// 默认最多保留的高频二元搭配条数（80 万对 `WITHOUT ROWID` SQLite + zstd 压缩后约 6–10 MB）
pub(crate) const DEFAULT_MAX_BIGRAMS: usize = 800_000;

/// 映射到 pliers Viterbi 的分值区间（严格低于个人 `BIGRAM_MAX = 4.5` 与 `CHAR_BONUS = 22.0`）
const SCORE_MIN: f64 = 0.5;
const SCORE_MAX: f64 = 4.0;
/// 视为“极强搭配”的 ARPA log10 概率上界
const LOG10_CEIL: f64 = -0.5;

/// 判断词是否适合进入中文二元语言模型（1..=6 个 CJK 汉字，排除标点、数字、西文与 `<unk>`/`<s>`/`</s>`）
fn is_clean_cjk_word(word: &str) -> bool {
    let mut len = 0usize;
    for ch in word.chars() {
        let cp = ch as u32;
        let is_cjk = matches!(
            cp,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF
        );
        if !is_cjk {
            return false;
        }
        len += 1;
        if len > 6 {
            return false;
        }
    }
    len >= 1
}

/// 将 ARPA `log10(P(next | prev))` 映射到 `[SCORE_MIN, SCORE_MAX]`
fn map_arpa_log10(log10_prob: f64, min_log10: f64) -> Option<f64> {
    if !log10_prob.is_finite() || log10_prob < min_log10 {
        return None;
    }
    let span = (LOG10_CEIL - min_log10).max(0.5);
    let ratio = ((log10_prob - min_log10) / span).clamp(0.0, 1.0);
    let score = SCORE_MIN + ratio * (SCORE_MAX - SCORE_MIN);
    // 保留两位小数，既省空间又足够区分同音候选
    Some((score * 100.0).round() / 100.0)
}

/// 从 ARPA 文件的 `\2-grams:` 段导入中文二元语言模型到 SQLite
pub(crate) fn import_arpa(
    path: &Path,
    out: &Path,
    min_log10: f64,
    max_bigrams: usize,
    started: Instant,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("ARPA 模型：{}", path.display());
    println!(
        "筛选规则 ：log10 >= {min_log10:.2}，上限 {max_bigrams} 对 → {}",
        out.display()
    );

    let file = File::open(path).map_err(|e| format!("打不开 {}：{e}", path.display()))?;
    let reader = BufReader::with_capacity(256 * 1024, file);

    let mut in_bigrams = false;
    let mut scanned: usize = 0;
    let mut entries: Vec<(String, String, f32)> = Vec::new();

    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('\\') {
            if trimmed == "\\2-grams:" {
                in_bigrams = true;
                continue;
            }
            if in_bigrams {
                // 进入 \3-grams: 或 \end\ 即结束
                break;
            }
            continue;
        }
        if !in_bigrams {
            continue;
        }
        scanned += 1;

        let mut cols = trimmed.split('\t');
        let Some(prob_raw) = cols.next() else {
            continue;
        };
        let Some(gram_raw) = cols.next() else {
            continue;
        };
        let Ok(log10_prob) = prob_raw.parse::<f64>() else {
            continue;
        };
        let Some(score) = map_arpa_log10(log10_prob, min_log10) else {
            continue;
        };

        let mut words = gram_raw.split_whitespace();
        let (Some(prev), Some(next), None) = (words.next(), words.next(), words.next()) else {
            continue;
        };
        if !is_clean_cjk_word(prev) || !is_clean_cjk_word(next) {
            continue;
        }
        entries.push((prev.to_string(), next.to_string(), score as f32));
    }

    if entries.is_empty() {
        return Err(format!(
            "在 {} 的 \\2-grams: 段中未找到任何有效中文二元搭配（共扫描 {scanned} 行）",
            path.display()
        )
        .into());
    }

    // 超出数量上限时按分值降序截断，优先保留最强搭配
    if max_bigrams > 0 && entries.len() > max_bigrams {
        entries.select_nth_unstable_by(max_bigrams, |a, b| b.2.total_cmp(&a.2));
        entries.truncate(max_bigrams);
    }
    // 按 (prev, next) 排序后再批量写入 WITHOUT ROWID 主键表，大幅降低 SQLite B-tree 页分裂并缩小体积
    entries.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let source_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "arpa".to_string());
    write_bigram_db(out, &entries, &format!("arpa:{source_name}"), started)
}

/// 从纯文本 TSV（`前词<TAB>后词<TAB>分值`）导入中文二元语言模型到 SQLite
pub(crate) fn import_bigram_tsv(
    path: &Path,
    out: &Path,
    max_bigrams: usize,
    started: Instant,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("Bigram 表：{}", path.display());
    println!("输出     ：{}", out.display());

    let file = File::open(path).map_err(|e| format!("打不开 {}：{e}", path.display()))?;
    let reader = BufReader::new(file);
    let mut entries: Vec<(String, String, f32)> = Vec::new();

    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut cols = trimmed.split('\t');
        let (Some(prev), Some(next), Some(score_raw)) = (cols.next(), cols.next(), cols.next())
        else {
            continue;
        };
        let prev = prev.trim();
        let next = next.trim();
        let Ok(raw_score) = score_raw.trim().parse::<f64>() else {
            continue;
        };
        if prev.is_empty() || next.is_empty() || !raw_score.is_finite() || raw_score <= 0.0 {
            continue;
        }
        let clamped = raw_score.clamp(0.1, SCORE_MAX);
        entries.push((prev.to_string(), next.to_string(), clamped as f32));
    }

    if entries.is_empty() {
        return Err(format!(
            "在 {} 中未解析到任何有效 `前词\\t后词\\t分值` 行",
            path.display()
        )
        .into());
    }

    if max_bigrams > 0 && entries.len() > max_bigrams {
        entries.select_nth_unstable_by(max_bigrams, |a, b| b.2.total_cmp(&a.2));
        entries.truncate(max_bigrams);
    }
    entries.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let source_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "tsv".to_string());
    write_bigram_db(out, &entries, &format!("tsv:{source_name}"), started)
}

fn write_bigram_db(
    out: &Path,
    entries: &[(String, String, f32)],
    source: &str,
    started: Instant,
) -> Result<(), Box<dyn std::error::Error>> {
    fresh_output(out)?;
    let conn = Connection::open(out)?;
    let _ = conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = OFF;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -131072;",
    );
    create_bigram_schema(&conn)?;

    let mut written: usize = 0;
    conn.execute("BEGIN", ())?;
    {
        let mut stmt = conn.prepare(
            "INSERT INTO bigram (prev, next, score) VALUES (?1, ?2, ?3)
             ON CONFLICT(prev, next) DO UPDATE SET score = MAX(score, excluded.score)",
        )?;
        for (idx, (prev, next, score)) in entries.iter().enumerate() {
            stmt.execute(rusqlite::params![prev, next, f64::from(*score)])?;
            written += 1;
            if (idx + 1) % BATCH == 0 {
                drop(stmt);
                conn.execute("COMMIT", ())?;
                conn.execute("BEGIN", ())?;
                stmt = conn.prepare(
                    "INSERT INTO bigram (prev, next, score) VALUES (?1, ?2, ?3)
                     ON CONFLICT(prev, next) DO UPDATE SET score = MAX(score, excluded.score)",
                )?;
            }
        }
    }
    conn.execute("COMMIT", ())?;

    let final_count: i64 = conn.query_row("SELECT count(*) FROM bigram", (), |r| r.get(0))?;
    for (key, value) in [
        ("source", source.to_string()),
        ("kind", "bigram-lm".to_string()),
        ("imported_at", now()),
        ("bigrams", final_count.to_string()),
    ] {
        conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            rusqlite::params![key, value],
        )?;
    }

    checkpoint(&conn, out)?;
    let _ = conn.execute("VACUUM", ());
    checkpoint(&conn, out)?;

    let size_mb = std::fs::metadata(out)
        .map(|m| m.len() as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0);
    println!(
        "语言模型：{} 对（输入 {} 条），{:.2} MB，耗时 {:.1}s → {}",
        final_count,
        written,
        size_mb,
        started.elapsed().as_secs_f32(),
        out.display()
    );
    Ok(())
}
