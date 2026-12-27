//! `pliers lookup <输入串>`：命令行试打工具。
//!
//! 不连接 Wayland 合成器、不抢键盘，按当前配置打开词库并逐键模拟敲击，
//! 打印每一步的候选列表与单键耗时，支持 `--scheme` / `--layout` / `--limit` / `--json`。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use pliers_engine::{Action, Config, Engine, Key, KeyInput};
use serde_json::json;

use crate::cli::LookupArgs;
use crate::ui;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct TempUserDb {
    path: PathBuf,
}

impl TempUserDb {
    fn clone_from(source: &Path) -> Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("pliers-lookup-{}-{id}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        if source.exists() {
            std::fs::copy(source, &path)?;
            pliers_engine::dict::restrict_private_permissions(&path);
        }
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempUserDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        for suffix in ["-wal", "-shm", "-journal"] {
            let sidecar = PathBuf::from(format!("{}{suffix}", self.path.display()));
            let _ = std::fs::remove_file(sidecar);
        }
    }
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

    let temp_user = TempUserDb::clone_from(&config.user_path())?;
    let started = Instant::now();
    let mut engine = Engine::from_config_with_user_path(&config, temp_user.path())?;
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
        let out = json!({
            "input": input,
            "scheme": engine.scheme_name(),
            "dict": config.active_dict_path().display().to_string(),
            "open_us": open_elapsed.as_micros() as u64,
            "worst_us": worst.as_micros() as u64,
            "committed": committed,
            "steps": steps_json,
        });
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
    fn 试打临时用户库复制原库且退出后清理不污染源文件() {
        let dir = std::env::temp_dir().join(format!("pliers-lookup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("user.db");
        std::fs::write(&src, b"original-user-db").unwrap();

        let cloned_path = {
            let guard = TempUserDb::clone_from(&src).unwrap();
            assert_eq!(std::fs::read(guard.path()).unwrap(), b"original-user-db");
            std::fs::write(guard.path(), b"mutated-in-lookup").unwrap();
            guard.path().to_path_buf()
        };

        assert!(!cloned_path.exists(), "退出后临时副本应自动删除");
        assert_eq!(
            std::fs::read(&src).unwrap(),
            b"original-user-db",
            "源 user.db 不应被试打污染"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
