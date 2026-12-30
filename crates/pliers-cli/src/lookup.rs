//! `pliers lookup <输入串>`：命令行试打工具。
//!
//! 不连接 Wayland 合成器、不抢键盘，按当前配置打开词库并逐键模拟敲击，
//! 打印每一步的候选列表与单键耗时，支持 `--scheme` / `--layout` / `--limit` / `--explain` / `--json`。

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use pliers_engine::{Action, Config, Engine, Key, KeyInput};
use serde_json::json;

use crate::cli::LookupArgs;
use crate::ui;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// 读取同一份已提交快照，包括尚未写回主文件的 WAL。临时目录随引擎一起清理。
fn snapshot_user_db(source: &Path, destination: &Path) -> Result<()> {
    if source.try_exists()? {
        let db = rusqlite::Connection::open_with_flags(
            source,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.backup(rusqlite::MAIN_DB, destination, None::<fn(_)>)?;
        pliers_engine::dict::restrict_private_permissions(destination);
    }
    Ok(())
}

struct StepRecord {
    typed: String,
    elapsed_us: u128,
    candidates: Vec<String>,
    selected: usize,
    note: Option<String>,
}

pub fn command(args: &LookupArgs) -> Result<()> {
    let input = args.input.as_str();
    let mut config = Config::load()?;
    if let Some(scheme) = args.scheme.as_deref() {
        match scheme {
            "full-pinyin" | "double-pinyin" | "wubi" => config.set("scheme.kind", scheme)?,
            "natural" | "flypy" | "mspy" => {
                config.set("scheme.kind", "double-pinyin")?;
                config.set("scheme.layout", scheme)?;
            }
            custom => {
                config.scheme = pliers_engine::SchemeConfig::Custom {
                    name: custom.to_string(),
                };
            }
        }
    }
    if let Some(layout) = args.layout.as_deref() {
        if args.scheme.is_none()
            && !matches!(
                config.scheme,
                pliers_engine::SchemeConfig::DoublePinyin { .. }
            )
        {
            config.set("scheme.kind", "double-pinyin")?;
        }
        config.set("scheme.layout", layout)?;
    }
    if let Some(limit) = args.limit {
        config.set("dict.max_candidates", &limit.to_string())?;
    }

    let temporary = tempfile::Builder::new()
        .prefix("pliers-lookup-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let temp_user = temporary.path().join("user.db");
    snapshot_user_db(&config.user_path(), &temp_user)?;
    let started = Instant::now();
    let mut engine = Engine::from_config_with_user_path(&config, &temp_user)?;
    let open_elapsed = started.elapsed();

    let mut typed = String::new();
    let mut worst = Duration::ZERO;
    let mut steps = Vec::new();

    for ch in input.chars() {
        typed.push(ch);
        let t0 = Instant::now();
        let action = engine.on_key(KeyInput::press(Key::Char(ch)));
        let spent = t0.elapsed();
        worst = worst.max(spent);

        match action {
            Action::UpdatePreedit(preedit) => steps.push(StepRecord {
                typed: typed.clone(),
                elapsed_us: spent.as_micros(),
                candidates: preedit.candidates,
                selected: preedit.selected,
                note: None,
            }),
            other => steps.push(StepRecord {
                typed: typed.clone(),
                elapsed_us: spent.as_micros(),
                candidates: Vec::new(),
                selected: 0,
                note: Some(format!("{other:?}")),
            }),
        }
    }

    let explanation = args.explain.then(|| engine.explain_page());
    let commit_action = engine.on_key(KeyInput::press(Key::SPACE));
    let committed = match &commit_action {
        Action::Commit(text) | Action::CommitAndForward(text) => Some(text.as_str()),
        Action::CommitAndContinue(text, _) => Some(text.as_str()),
        _ => None,
    };

    if args.json {
        let steps_json: Vec<_> = steps
            .iter()
            .map(|s| {
                json!({
                    "typed": s.typed,
                    "elapsed_us": s.elapsed_us as u64,
                    "selected": s.selected,
                    "candidates": s.candidates,
                })
            })
            .collect();
        let mut out = json!({
            "input": input,
            "scheme": engine.scheme_name(),
            "dict": config.active_dict_path().display().to_string(),
            "open_us": open_elapsed.as_micros() as u64,
            "worst_us": worst.as_micros() as u64,
            "committed": committed,
            "steps": steps_json,
        });
        if let Some(details) = explanation {
            out["explanation"] = serde_json::to_value(details)?;
        }
        println!("{}", serde_json::to_string(&out)?);
        return Ok(());
    }

    let source_display = match &config.scheme {
        pliers_engine::SchemeConfig::Custom { name } => {
            match pliers_engine::custom_scheme::load(name) {
                Ok((file, path)) if file.is_standalone_table(&path) => {
                    format!("{}（独立码表）", path.display())
                }
                _ => config.active_dict_path().display().to_string(),
            }
        }
        _ => config.active_dict_path().display().to_string(),
    };
    println!(
        "{}  {} · {}（打开 {:.2?}）\n",
        ui::heading("试打结果"),
        engine.scheme_label(),
        ui::dim(source_display),
        open_elapsed
    );

    let col_width = input.chars().count().clamp(8, 16) + 2;
    for s in &steps {
        let spent = format_us(s.elapsed_us);
        if let Some(note) = &s.note {
            println!("  {}  {:>8}  → {note}", ui::pad(&s.typed, col_width), spent);
            continue;
        }
        let rendered: Vec<String> = s
            .candidates
            .iter()
            .enumerate()
            .map(|(i, word)| {
                if i == s.selected {
                    ui::command(format!("[{word}]"))
                } else {
                    word.clone()
                }
            })
            .collect();
        println!(
            "  {}  {}  {}",
            ui::pad(&s.typed, col_width),
            ui::dim(format!("{spent:>8}")),
            rendered.join(" ")
        );
    }

    if let Some(details) = explanation {
        println!("\n  {}", ui::heading("当前页候选评分"));
        for item in details {
            print!("  {}  {}", item.text, item.code.as_deref().unwrap_or("—"));
            if let Some(weight) = item.weight {
                print!("  词库权重 {weight}");
            }
            if let Some(score) = item.sentence {
                print!(
                    "  {}  词段 {:.2}  搭配 {:+.2}  词段调频 {:+.2}  整句 {:.2}",
                    item.segments.join("/"),
                    score.lexical,
                    score.bigram,
                    score.personal,
                    score.total()
                );
            }
            if let Some(boost) = item.boost {
                print!("  整词调频 +{boost}");
            }
            println!();
        }
    }
    println!();
    match committed {
        Some(text) => println!("  {} {}", ui::dim("空格上屏"), ui::good(text)),
        None => println!("  {} {commit_action:?}", ui::dim("空格结果")),
    }
    println!(
        "  {}",
        ui::dim(format!("最慢单键：{}", format_us(worst.as_micros())))
    );
    Ok(())
}

fn format_us(us: u128) -> String {
    if us >= 1000 {
        format!("{:.2}ms", us as f64 / 1000.0)
    } else {
        format!("{us}µs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 试打快照包含未写回的已提交记录且不会修改原库() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.db");
        let temporary = tempfile::tempdir().unwrap();
        let dest = temporary.path().join("user.db");
        let writer = rusqlite::Connection::open(&source).unwrap();
        writer
            .execute_batch(
                "PRAGMA journal_mode=WAL;
            CREATE TABLE sample (word TEXT);
            PRAGMA wal_checkpoint(TRUNCATE);
            INSERT INTO sample VALUES ('你好');
            BEGIN;
            INSERT INTO sample VALUES ('未提交');",
            )
            .unwrap();
        snapshot_user_db(&source, &dest).unwrap();
        let snapshot = rusqlite::Connection::open(&dest).unwrap();
        let words = |db: &rusqlite::Connection| {
            db.query_row("SELECT group_concat(word) FROM sample", (), |r| {
                r.get::<_, String>(0)
            })
            .unwrap()
        };
        assert_eq!(words(&snapshot), "你好");
        snapshot.execute("DELETE FROM sample", ()).unwrap();
        writer.execute_batch("ROLLBACK").unwrap();
        assert_eq!(words(&writer), "你好");
        drop(snapshot);
        drop(temporary);
        assert!(!dest.exists());
    }
}
