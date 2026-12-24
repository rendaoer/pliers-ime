//! `pliers lookup <输入串>`：命令行试打工具。
//!
//! 不连接 Wayland 合成器、不抢键盘，按当前配置打开词库并逐键模拟敲击，
//! 打印每一步的候选列表与单键耗时，支持 `--scheme` / `--layout` / `--limit` / `--json`。

use std::time::{Duration, Instant};

use pliers_engine::{Action, Config, Engine, KeyInput};

use crate::args::{FlagSpec, Parsed};
use crate::{help, pick, ui};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const SPECS: &[FlagSpec] = &[
    FlagSpec::value("scheme", Some('s')),
    FlagSpec::value("layout", Some('l')),
    FlagSpec::value("limit", Some('n')),
    FlagSpec::switch("json", Some('j')),
];

struct StepRecord {
    typed: String,
    elapsed_us: u128,
    candidates: Vec<String>,
    selected: usize,
    note: Option<String>,
}

pub fn command(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, SPECS, "lookup")?;
    if parsed.help {
        print!("{}", help::subcommand("lookup"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "lookup")?;

    let Some(input) = parsed.at(0) else {
        return Err("请提供要试打的输入串，例如：`pliers lookup nihao`".into());
    };

    let mut config = Config::load()?;
    if let Some(scheme) = parsed.value("scheme") {
        match scheme {
            "full-pinyin" | "double-pinyin" | "wubi" => config.set("scheme.kind", scheme)?,
            "natural" | "flypy" | "mspy" => {
                config.set("scheme.kind", "double-pinyin")?;
                config.set("scheme.layout", scheme)?;
            }
            custom => {
                // 当作自定义方案名或路径
                config.scheme = pliers_engine::SchemeConfig::Custom {
                    name: custom.to_string(),
                };
            }
        }
    }
    if let Some(layout) = parsed.value("layout") {
        // 指定了双拼键位时自动切到 double-pinyin，省得多敲一个 `-s double-pinyin`
        if parsed.value("scheme").is_none()
            && !matches!(config.scheme, pliers_engine::SchemeConfig::DoublePinyin { .. })
        {
            config.set("scheme.kind", "double-pinyin")?;
        }
        config.set("scheme.layout", layout)?;
    }
    if let Some(limit) = parsed.value("limit") {
        config.set("dict.max_candidates", limit)?;
    }

    let started = Instant::now();
    let mut engine = Engine::from_config(&config)?;
    let open_elapsed = started.elapsed();
    let json = parsed.has("json");

    let mut typed = String::new();
    let mut worst = Duration::ZERO;
    let mut steps = Vec::new();

    for ch in input.chars() {
        typed.push(ch);
        let t0 = Instant::now();
        let action = engine.on_key(KeyInput {
            keycode: 0,
            keysym: ch as u32,
            pressed: true,
            shortcut: false,
            ctrl: false,
            active: true,
        });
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

    let commit_action = engine.on_key(KeyInput {
        keycode: 57,
        keysym: pliers_engine::KEY_SPACE,
        pressed: true,
        shortcut: false,
        ctrl: false,
        active: true,
    });
    let committed = match &commit_action {
        Action::Commit(text) | Action::CommitAndForward(text) => Some(text.as_str()),
        Action::CommitAndContinue(text, _) => Some(text.as_str()),
        _ => None,
    };

    if json {
        let steps_json: Vec<String> = steps
            .iter()
            .map(|s| {
                let cands: Vec<String> = s.candidates.iter().map(|c| ui::json_str(c)).collect();
                ui::json_object(&[
                    ("typed", ui::json_str(&s.typed)),
                    ("elapsed_us", s.elapsed_us.to_string()),
                    ("selected", s.selected.to_string()),
                    ("candidates", ui::json_array(&cands)),
                ])
            })
            .collect();
        println!(
            "{}",
            ui::json_object(&[
                ("input", ui::json_str(input)),
                ("scheme", ui::json_str(engine.scheme_name())),
                (
                    "dict",
                    ui::json_str(&config.active_dict_path().display().to_string()),
                ),
                ("open_us", open_elapsed.as_micros().to_string()),
                ("worst_us", worst.as_micros().to_string()),
                (
                    "committed",
                    committed.map_or("null".to_string(), ui::json_str),
                ),
                ("steps", ui::json_array(&steps_json)),
            ])
        );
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
            println!("  {}  {:>8}  → {note}", pick::pad(&s.typed, col_width), spent);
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
            pick::pad(&s.typed, col_width),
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
