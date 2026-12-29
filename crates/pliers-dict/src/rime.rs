//! Rime `.dict.yaml` 拼音词库解析、声调归一化与批量导入。

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Instant;

use pliers_engine::Layout;
use rusqlite::Connection;

use crate::{BATCH, RIME_MAX_WEIGHT};

/// 一行 rime 词条：`(词, 拼音, 权重)`。`Err` 是读文件本身出的错
type RimeRow = Result<ParsedLine, String>;

/// 一行 rime 词库解析出来的结果。
///
/// `Skipped` 是"这一行不像词条" —— 不是错，但得让用户知道，不然"怎么少了一批词"
/// 永远查不出来（以前是静默丢掉的）
pub(crate) enum ParsedLine {
    Row {
        text: String,
        code: String,
        weight: i64,
    },
    Skipped {
        line: String,
        reason: &'static str,
    },
}

/// 导入结果：词条数、单字数、音节表
pub(crate) struct Imported {
    pub(crate) words: usize,
    pub(crate) singles: usize,
    pub(crate) syllables: HashSet<String>,
    pub(crate) weight_source: String,
    pub(crate) source: String,
    /// 读的时候跳过了哪些行（原来的行 + 为什么）：格式不对时这条最有用
    pub(crate) skipped: Vec<(String, &'static str)>,
}

pub(crate) fn import_rime(
    conn: &Connection,
    paths: &[PathBuf],
    started: Instant,
) -> Result<Imported, Box<dyn std::error::Error>> {
    let files = rime_files(paths)?;
    for path in &files {
        println!("  读 {}", path.display());
    }

    // 第一遍：量出权重分布与单字数，顺手收音节
    let mut min_weight = i64::MAX;
    let mut max_weight = 0i64;
    let mut syllables = HashSet::new();
    let mut lines = 0usize;
    let mut singles_est = 0usize;
    let mut exotic = 0usize;
    let mut skipped: Vec<(String, &'static str)> = Vec::new();
    for path in &files {
        for row in rime_lines(path)? {
            match row? {
                ParsedLine::Row { text, code, weight } => {
                    min_weight = min_weight.min(weight);
                    max_weight = max_weight.max(weight);
                    if text.chars().count() == 1 {
                        singles_est += 1;
                    }
                    for syl in code.split(' ') {
                        if usable_syllable(syl) {
                            syllables.insert(syl.to_string());
                        } else {
                            exotic += 1;
                        }
                    }
                    lines += 1;
                }
                ParsedLine::Skipped { line, reason } => skipped.push((line, reason)),
            }
        }
    }
    if lines == 0 || max_weight == 0 {
        return Err(format!(
            "这几个文件里一行词条都没读到。\n\n\
             rime 词库（.dict.yaml）的格式是这样的：\n\
             \x20   ---                    ← YAML 头开始（这一段会跳过）\n\
             \x20   name: mydict\n\
             \x20   ...                    ← YAML 头结束\n\
             \x20   你好\tni hao\t3000000    ← 词<TAB>拼音<TAB>权重（权重可省，默认 1）\n\
             \x20   你\tni\t500000\n\
             音节表也是从这些拼音码里收集的，所以必须有 --rime 这一份。\n\n\
             {}",
            match skipped.first() {
                Some((line, reason)) =>
                    format!("你给的文件里，第一行像词条的读出来是这样：\n  {line:?} —— {reason}"),
                None => "（文件里一行非空内容都没有？）".to_string(),
            }
        )
        .into());
    }

    // 三种权重分布：
    // 1. 无权重/等权词表（如 zhwiki 全部为 1）：不能放大到 8000 万，统一给温和默认权重 500，避免压垮主词库常用词；
    // 2. 纯扩展词包（超过 1000 行但没有完整单字表，如 ext/tencent/others）：保留原权重尺度（仅超 8000 万时下调）；
    // 3. 含单字表的完整主词库（如白霜/万象/雾凇）：等比缩放到 8000 万上限，与调频步长对齐。
    const UNWEIGHTED_DEFAULT: i64 = 500;
    let is_flat_unweighted = lines > 1 && min_weight == max_weight;
    let is_extension_only = lines >= 1_000 && singles_est < 1_000;
    let (scale, flat_weight, weight_source) = if is_flat_unweighted {
        println!(
            "  读到 {lines} 行（无区分权重，全为 {max_weight}），统一赋予温和默认权重 {UNWEIGHTED_DEFAULT}"
        );
        (
            1.0,
            Some(UNWEIGHTED_DEFAULT),
            format!("无权重扩展词表（统一温和权重 {UNWEIGHTED_DEFAULT}）"),
        )
    } else if is_extension_only {
        let s = if max_weight > RIME_MAX_WEIGHT as i64 {
            RIME_MAX_WEIGHT / max_weight as f64
        } else {
            1.0
        };
        println!(
            "  读到 {lines} 行（扩展词包，单字 {singles_est}），最大权重 {max_weight}，缩放 ×{s:.2}"
        );
        (s, None, "扩展词包保留原权重尺度".to_string())
    } else {
        let s = RIME_MAX_WEIGHT / max_weight as f64;
        println!("  读到 {lines} 行，最大权重 {max_weight}，等比缩放 ×{s:.2}");
        (
            s,
            None,
            format!("rime 词库自带权重（等比缩放到上限 {RIME_MAX_WEIGHT:.0}）"),
        )
    };
    if exotic > 0 {
        println!("  筛掉 {exotic} 个偏门音节（三套双拼键位都打不出来的，比如 `lvan`）");
    }

    // 第二遍：写库（同名同码冲突时取最大权重，如万象中 ń 与 ńg 均归一为 en 时保留高权重）
    let mut stmt = conn.prepare(
        "INSERT INTO word (scheme, code, text, weight) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(scheme, code, text) DO UPDATE SET weight = MAX(weight, excluded.weight)",
    )?;
    conn.execute("BEGIN", ())?;
    let mut words = 0usize;
    let mut singles = 0usize;
    for path in &files {
        for row in rime_lines(path)? {
            let ParsedLine::Row { text, code, weight } = row? else {
                continue; // 跳过的不算词条（第一遍已经报过了）
            };
            let weight = flat_weight.unwrap_or_else(|| {
                ((weight as f64 * scale).round() as i64).clamp(1, RIME_MAX_WEIGHT as i64)
            });
            let single = text.chars().count() == 1;
            // INSERT OR IGNORE：重复行（同方案同码同词）不会插进去，
            // 按实际插入的行数记，meta 里的总数才对得上库里的行数
            let inserted = stmt.execute(rusqlite::params!["pinyin", code, text, weight])?;
            if inserted > 0 {
                if single {
                    singles += 1;
                }
                words += 1;
            }
            if words.is_multiple_of(BATCH) {
                conn.execute("COMMIT", ())?;
                conn.execute("BEGIN", ())?;
                println!(
                    "  {words} 词（{:.0}s，{:.0} 词/秒）",
                    started.elapsed().as_secs_f32(),
                    words as f32 / started.elapsed().as_secs_f32()
                );
            }
        }
    }
    drop(stmt);
    conn.execute("COMMIT", ())?;
    println!(
        "  词条导入完成：{words} 个（其中单字 {singles} 个）（{:.0}s）",
        started.elapsed().as_secs_f32()
    );

    Ok(Imported {
        words,
        singles,
        skipped,
        syllables,
        weight_source,
        source: paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("、"),
    })
}

/// 把 `--rime` 给的路径摊平成文件列表：目录就取里面的 `.dict.yaml`
pub(crate) fn rime_files(paths: &[PathBuf]) -> Result<Vec<PathBuf>, Box<dyn std::error::Error>> {
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            let mut found: Vec<PathBuf> = std::fs::read_dir(path)?
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|file| has_ext(file, ".dict.yaml"))
                // corrections 是"纠错表"（错词 → 正词），不是候选词库，混进来会出怪候选
                .filter(|file| {
                    !file
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy().starts_with("corrections"))
                })
                .collect();
            found.sort();
            files.extend(found);
        } else if path.exists() {
            files.push(path.clone());
        } else {
            return Err(format!("{} 不存在", path.display()).into());
        }
    }
    if files.is_empty() {
        return Err("没找到 .dict.yaml（--rime 给目录或文件都行）".into());
    }
    Ok(files)
}

fn has_ext(path: &Path, ext: &str) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with(ext))
}

/// 一行一行吐 rime 词条：`(词, 拼音, 权重)`
///
/// 跳过空行、`#` 注释，以及 `---` 到 `...` 之间的 YAML 元信息。
/// 码里带大写、数字、符号的行直接跳过（英文缩写、表情那些）
pub(crate) fn rime_lines(
    path: &Path,
) -> Result<impl Iterator<Item = RimeRow>, Box<dyn std::error::Error>> {
    let file = BufReader::with_capacity(1 << 20, File::open(path)?);
    let path = path.to_path_buf();
    let mut in_header = false;
    let rows = file.lines().filter_map(move |line| {
        let line = match line {
            Ok(line) => line,
            Err(e) => return Some(Err(format!("读 {} 出错：{e}", path.display()))),
        };
        let line = line.trim_end();
        if line == "---" {
            in_header = true;
            return None;
        }
        if line == "..." {
            in_header = false;
            return None;
        }
        // YAML 头、空行、`#` 注释都是正常的，不算"跳过"
        if in_header || line.is_empty() || line.starts_with('#') {
            return None;
        }
        let mut parts = line.split('\t');
        let text = parts.next().unwrap_or("").trim();
        let code = parts.next();
        let skip = |reason: &'static str| {
            Some(Ok(ParsedLine::Skipped {
                line: line.to_string(),
                reason,
            }))
        };
        let Some(code) = code else {
            return skip("只有一列：要 `词<TAB>拼音<TAB>权重`（用制表符分开）");
        };
        let code = code.trim();
        if text.is_empty() {
            return skip("第一列（词）是空的");
        }
        if code.is_empty() {
            return skip("第二列（拼音码）是空的");
        }
        let Some(code) = pliers_engine::packs::normalize_pinyin_code(code) else {
            return skip(
                "第二列不像拼音码（要空格分开的小写音节，比如 `ni hao` 或带声调 `nǐ hǎo`）",
            );
        };
        let weight: i64 = parts
            .next()
            .and_then(|w| w.trim().parse().ok())
            .unwrap_or(1);
        Some(Ok(ParsedLine::Row {
            text: text.to_string(),
            code,
            weight,
        }))
    });
    Ok(rows)
}

/// 这些词在词库里另有常规读音（`luan`）能打，筛掉不影响使用。
///
/// 音节表是**给切词用的**（`Segmenter`），所以标准就是"方案能不能打出来"，
/// 而不是"拼音学上存不存在"
pub(crate) fn usable_syllable(syllable: &str) -> bool {
    ["natural", "flypy", "mspy"]
        .iter()
        .all(|name| Layout::preset(name).is_some_and(|layout| layout.encode(syllable).is_some()))
}

/// 导入码表：每行 `词<TAB>码[<TAB>权重]`（rime 那种 .txt 码表就是这格式）
/// 报一下"哪些行不像词条、为什么"。
///
/// 静默跳过是最坑的：文件里 90% 的行格式不对，用户只会看到"导入 300 条"，
/// 完全不知道少了一批 —— 所以这里至少把前几行和原因贴出来
pub(crate) fn report_skipped(skipped: &[(String, &'static str)]) {
    if skipped.is_empty() {
        return;
    }
    println!(
        "  跳过 {} 行（不像 `词<TAB>拼音<TAB>权重`）：",
        skipped.len()
    );
    for (line, reason) in skipped.iter().take(3) {
        println!("    {line:?} —— {reason}");
    }
    if skipped.len() > 3 {
        println!("    ……还有 {} 行", skipped.len() - 3);
    }
}
