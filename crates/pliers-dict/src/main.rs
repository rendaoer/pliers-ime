//! 把 rime 词库导成 pliers 用的 SQLite 词库。
//!
//! ```text
//! cargo run -p pliers-dict --release -- \
//!     --rime ~/.cache/pliers/rime-frost \
//!     --out  ~/.local/share/pliers/pinyin.db
//! ```
//!
//! rime 词库（[白霜拼音](https://github.com/gaboolic/rime-frost) /
//! [雾凇拼音](https://github.com/iDvel/rime-ice) 那种 `.dict.yaml`）每行是
//! `词<TAB>拼音<TAB>权重`，拼音用空格分音节 —— 跟 `word.code` 存的格式**一模一样**，
//! 所以除了跳过 YAML 文件头，几乎不用转换。三个白送的好处：
//!
//! * **多音字不用猜**：`长` 就是两行（`chang` 一行、`zhang` 一行），各自带权重
//! * **不用另挂词频表**：权重是语料统计出来的
//! * **单字是现成的**：字表本身就是 `8105.dict.yaml` 这种文件，不用从双字词里反推
//!
//! 权重会等比缩放到 [`RIME_MAX_WEIGHT`]（跟"用户调频 +100 万/次"同一个量纲）。
//!
//! `pliers build pinyin` 会自动下语料再调这个程序，平时不用手敲上面的命令。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use pliers_engine::dict::create_schema;

mod lm_import;
mod rime;
mod table;
#[cfg(test)]
mod tests;

use lm_import::{DEFAULT_MAX_BIGRAMS, DEFAULT_MIN_LOG10, import_arpa, import_bigram_tsv};
use rime::{import_rime, report_skipped};
use table::{import_code_table, read_english_lists};

use rusqlite::Connection;

/// 每多少行提交一次（一次性开一个大事务会把内存吃光）
const BATCH: usize = 50_000;

/// 权重缩放后的上限。
///
/// rime 词库的权重是语料统计的原始频次，量纲和"用户调频"（`user_word` 那
/// 选一次 +100 万）不一定对得上。不缩放的话可能两个方向都出问题：太小则选过一次的词
/// 永远第一、连「的」「你」都翻不了身，太大则调频等于没调。
/// 8000 万是照 jieba 那套（词频 ×10，最大的「的」约 8000 万）定的，
/// 于是"选过十次的词能压过绝大多数常用词，但压不过顶级高频词"这条手感保持不变。
const RIME_MAX_WEIGHT: f64 = 80_000_000.0;

fn main() {
    if let Err(e) = run() {
        eprintln!("导入失败：{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse()?;
    let started = Instant::now();

    // ---- 统计语言模型（ARPA / TSV Bigram）：独立语言模型词包（如 cn-lm.db）----
    if let Some(arpa) = &args.arpa {
        return import_arpa(arpa, &args.out, args.min_log10, args.max_bigrams, started);
    }
    if let Some(bigram) = &args.bigram {
        return import_bigram_tsv(bigram, &args.out, args.max_bigrams, started);
    }

    // ---- 英文词表：另一个库（english.db），跟词库那套表无关 ----
    if !args.english.is_empty() {
        let words = read_english_lists(&args.english)?;
        pliers_engine::english::write_db(&args.out, &words)?;
        println!("英文词表：{} 个词 → {}", words.len(), args.out.display());
        return Ok(());
    }

    // ---- 码表（五笔/郑码/仓颉）：**自己的一个库**（默认 wubi.db）----
    if let (Some(table), Some(scheme)) = (&args.table, &args.table_scheme) {
        return import_code_table(table, scheme, &args.out, started);
    }

    println!(
        "rime 词库：{}",
        args.rime
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("、")
    );
    println!("输出     ：{}", args.out.display());
    println!();

    fresh_output(&args.out)?;

    let conn = Connection::open(&args.out)?;
    create_schema(&conn)?;

    let imported = import_rime(&conn, &args.rime, started)?;
    report_skipped(&imported.skipped);

    // ---- 音节表 + meta ----
    let mut sorted: Vec<&str> = imported.syllables.iter().map(String::as_str).collect();
    sorted.sort();
    seed_syllables(&conn, &sorted)?;
    let count = pliers_engine::dict::build_abbreviation_table(&conn)?;
    println!("  已预建 {count} 条简拼索引");

    for (key, value) in [
        ("source", imported.source.clone()),
        ("freq", imported.weight_source.clone()),
        ("imported_at", now()),
        ("words", imported.words.to_string()),
        ("singles", imported.singles.to_string()),
        // 每种方案多少行的小抄：`pliers status` 直接读它，不用再 count(*) 扫全表
        ("schemes", format!("pinyin={}", imported.words)),
    ] {
        conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            rusqlite::params![key, value],
        )?;
    }

    let size = std::fs::metadata(&args.out)?.len();
    println!();
    println!(
        "音节 {} 个，词库 {} MB，总共 {:.0}s",
        sorted.len(),
        size / 1024 / 1024,
        started.elapsed().as_secs_f32()
    );

    checkpoint(&conn, &args.out)?;

    println!("搞定：{}", args.out.display());
    Ok(())
}

/// 每次重新导入都从零开始：库是**可以随时重建的派生物**，用户数据在另一个文件
/// （user.db）里，跟这个文件无关 —— 所以旧库直接扔，不留 .bak（以前留，是因为用户数据
/// 混在里面；现在那几十 MB 的备份只是占地方，重建一次也就几秒）
fn fresh_output(out: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if out.exists() {
        std::fs::remove_file(out)?;
        println!("覆盖旧库 {}", out.display());
    }
    // 旧库的 WAL / SHM 还留着的话，新库会被它污染
    for extra in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(PathBuf::from(format!("{}{extra}", out.display())));
    }
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// 音节表：拼音靠它切词，码表用不着 —— 但两个库结构一样，读写代码才只有一套
fn seed_syllables(conn: &Connection, syllables: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let mut stmt = conn.prepare("INSERT OR IGNORE INTO syllable (syl) VALUES (?1)")?;
    conn.execute("BEGIN", ())?;
    for syl in syllables {
        stmt.execute(rusqlite::params![*syl])?;
    }
    drop(stmt);
    conn.execute("COMMIT", ())?;
    Ok(())
}

/// 把 WAL 收进主库，让 .db 成为**自包含**的一个文件。
///
/// 这一步不能省：库是要被拷来拷去的（发布成 Release 资产、mock 测试拷副本、
/// 手动 scp 到别的机器），只拷 .db 而落下 -wal 的话，拿到的是一个不完整的库 ——
/// 最典型的是"音节表是空的"（音节是最后写的，全在 WAL 里），输入法直接起不来。
/// 注意这条 PRAGMA 会回一行结果，得用 query 把它读掉（execute 会报 unexpected row）
fn checkpoint(conn: &Connection, out: &Path) -> Result<(), Box<dyn std::error::Error>> {
    {
        let mut stmt = conn.prepare("PRAGMA wal_checkpoint(TRUNCATE)")?;
        let mut rows = stmt.query(())?;
        while rows.next()?.is_some() {}
    }
    let wal = PathBuf::from(format!("{}-wal", out.display()));
    match std::fs::metadata(&wal) {
        Ok(meta) if meta.len() > 0 => println!(
            "注意：{} 还有 {} 字节没并回主库（拷这个库时记得连它一起拷）",
            wal.display(),
            meta.len()
        ),
        _ => {}
    }
    Ok(())
}

/// 导入时间（秒）
fn now() -> String {
    format!(
        "{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    )
}

/// 命令行参数（由 `clap` 派生）
#[derive(Debug, clap::Parser)]
#[command(
    name = "pliers-dict",
    version,
    about = "pliers 词库导入工具：将 Rime YAML / 码表文本 / 英文词表 / ARPA 语言模型导入为 SQLite",
    after_help = "示例：\n\
                  \x20 pliers-dict --rime <词库.yaml|目录> [--out ~/.local/share/pliers/pinyin.db]\n\
                  \x20 pliers-dict --table <码表.txt> --table-scheme wubi [--out ~/.local/share/pliers/wubi.db]\n\
                  \x20 pliers-dict --english <词表.txt|目录> [--out ~/.local/share/pliers/english.db]\n\
                  \x20 pliers-dict --arpa <lm_sc.arpa> --out ~/.local/share/pliers/packs/pinyin/cn-lm.db\n\
                  \x20 pliers-dict --bigram <bigram.tsv> --out ~/.local/share/pliers/packs/pinyin/cn-lm.db\n\n\
                  一次只导入一种模式（拼音、码表、英文、语言模型各写各的库，互不覆盖）。"
)]
struct RawArgs {
    /// 输出的 SQLite 文件（省略时按模式自动取默认路径）
    #[arg(long, value_name = "路径")]
    out: Option<PathBuf>,

    /// Rime 拼音词库文件（.dict.yaml）或包含它们的目录（可重复指定）
    #[arg(long, value_name = "词库.yaml|目录")]
    rime: Vec<PathBuf>,

    /// 码表文件（五笔 / 郑码 / 仓颉，每行 `词<TAB>码[<TAB>权重]`）
    #[arg(long, value_name = "码表.txt")]
    table: Option<PathBuf>,

    /// `--table` 对应的库内方案名（需与配置里的 `scheme.name` 一致）
    #[arg(long, value_name = "方案名")]
    table_scheme: Option<String>,

    /// 英文候选词表文件或目录（一行一个词，可重复指定）
    #[arg(long, value_name = "词表.txt|目录")]
    english: Vec<PathBuf>,

    /// ARPA 格式统计语言模型文件（提取 `\2-grams:`，如 fcitx/libime 的 `lm_sc.arpa`）
    #[arg(long, value_name = "模型.arpa")]
    arpa: Option<PathBuf>,

    /// 自定义二元搭配 TSV 文件（每行 `前词<TAB>后词<TAB>分值`）
    #[arg(long, value_name = "搭配.tsv")]
    bigram: Option<PathBuf>,

    /// `--arpa` 筛选最低 log10 概率阈值（默认 -4.6）
    #[arg(long, default_value_t = DEFAULT_MIN_LOG10, allow_hyphen_values = true)]
    min_log10: f64,

    /// `--arpa` / `--bigram` 最多保留的二元搭配条数（默认 800000，0 表示不限制）
    #[arg(long, default_value_t = DEFAULT_MAX_BIGRAMS)]
    max_bigrams: usize,
}

struct Args {
    out: PathBuf,
    rime: Vec<PathBuf>,
    table: Option<PathBuf>,
    table_scheme: Option<String>,
    english: Vec<PathBuf>,
    arpa: Option<PathBuf>,
    bigram: Option<PathBuf>,
    min_log10: f64,
    max_bigrams: usize,
}

impl Args {
    fn parse() -> Result<Self, Box<dyn std::error::Error>> {
        let raw = <RawArgs as clap::Parser>::parse();

        if raw.rime.is_empty()
            && raw.table.is_none()
            && raw.english.is_empty()
            && raw.arpa.is_none()
            && raw.bigram.is_none()
        {
            return Err(
                "要给 --rime <词库>（推荐：pliers dict build pinyin 会自动下语料）\n\
                        或者 --table <码表> --table-scheme wubi（推荐：pliers dict build wubi <码表>）\n\
                        或者 --english <英文词表>\n\
                        或者 --arpa <lm_sc.arpa> / --bigram <bigram.tsv>"
                    .into(),
            );
        }
        let kinds = [
            (!raw.rime.is_empty()).then_some("--rime"),
            raw.table.is_some().then_some("--table"),
            (!raw.english.is_empty()).then_some("--english"),
            raw.arpa.is_some().then_some("--arpa"),
            raw.bigram.is_some().then_some("--bigram"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        if kinds.len() > 1 {
            return Err(format!(
                "一次只能给一种（给的是 {}）—— 不同输入各写各的库，分几次跑：\n\
                 \x20 pliers-dict --rime <语料> --out ~/.local/share/pliers/pinyin.db\n\
                 \x20 pliers-dict --table <码表> --table-scheme wubi --out ~/.local/share/pliers/wubi.db\n\
                 \x20 pliers-dict --english <词表> --out ~/.local/share/pliers/english.db\n\
                 \x20 pliers-dict --arpa <lm_sc.arpa> --out ~/.local/share/pliers/packs/pinyin/cn-lm.db",
                kinds.join(" + ")
            )
            .into());
        }
        if raw.table.is_some() && raw.table_scheme.is_none() {
            return Err(
                "--table 还要 `--table-scheme <名字>`（这批码在库里叫什么，默认方案用它）：\n\
                 \x20 pliers-dict --table 五笔.txt --table-scheme wubi --out ~/.local/share/pliers/wubi.db"
                    .into(),
            );
        }

        let out = raw.out.unwrap_or_else(|| {
            if raw.arpa.is_some() || raw.bigram.is_some() {
                pliers_engine::config::default_packs_dir()
                    .join("pinyin")
                    .join("cn-lm.db")
            } else if !raw.english.is_empty() {
                pliers_engine::config::default_english_path()
            } else if raw.table.is_some() {
                pliers_engine::config::default_wubi_path()
            } else {
                pliers_engine::config::default_dict_path()
            }
        });
        let _ = std::io::stdout().flush();
        Ok(Self {
            out,
            rime: raw.rime,
            table: raw.table,
            table_scheme: raw.table_scheme,
            english: raw.english,
            arpa: raw.arpa,
            bigram: raw.bigram,
            min_log10: raw.min_log10,
            max_bigrams: raw.max_bigrams,
        })
    }
}
