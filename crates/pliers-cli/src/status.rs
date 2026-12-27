//! `pliers status` 与 `pliers path`：查看运行状态、词库状态和所有文件路径（支持 `--json`）。

use std::path::PathBuf;

use pliers_engine::Config;
use serde_json::{Map, Value, json};

use crate::cli::{DictKindArg, PathArgs, StatusArgs};
use crate::client::{self, Fields, Reply};
use crate::{dict, english, ui};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// `pliers status [pinyin|wubi|english] [--json]`
pub fn status_command(args: &StatusArgs) -> Result<()> {
    if args.json {
        return status_json(args.kind);
    }

    match args.kind {
        None => {
            let running = instance_section();
            if running.is_some() {
                println!();
                println!(
                    "{}",
                    ui::note("更细的词库体检：先停掉实例，再 pliers status pinyin / english")
                );
                return Ok(());
            }
            println!();
            dict::report()?;
            if wubi_matters() {
                println!();
                dict::wubi_report()?;
            }
            println!();
            english::report()?;
        }
        Some(DictKindArg::Pinyin) => dict::report()?,
        Some(DictKindArg::Wubi) => dict::wubi_report()?,
        Some(DictKindArg::English) => english::report()?,
    }
    Ok(())
}

fn wubi_matters() -> bool {
    dict::wubi_path().exists()
        || matches!(
            Config::load().map(|config| config.scheme),
            Ok(pliers_engine::SchemeConfig::Wubi { .. })
        )
}

fn instance_section() -> Option<Fields> {
    match client::ask("status") {
        Ok(Reply::Done(payload)) => {
            let fields = Fields::parse(&payload);
            println!(
                "{}",
                ui::row(
                    "实例",
                    format!("{}（socket {}）", ui::good("正在跑"), fields.get("socket"))
                )
            );
            client::print_status(&fields);
            Some(fields)
        }
        Ok(Reply::Failed(message)) => {
            println!("{}", ui::row("实例", format!("问不动它：{message}")));
            None
        }
        Err(_) => {
            println!(
                "{}",
                ui::row(
                    "实例",
                    format!("{}（配置本身：pliers config show）", ui::dim("没在跑"))
                )
            );
            None
        }
    }
}

fn status_json(kind: Option<DictKindArg>) -> Result<()> {
    let config = Config::load().unwrap_or_default();
    let file_info = |path: &std::path::Path| -> Value {
        let meta = std::fs::metadata(path).ok();
        json!({
            "path": path.display().to_string(),
            "exists": meta.is_some(),
            "bytes": meta.map(|m| m.len()),
        })
    };

    let output = match kind {
        None => {
            let (running, instance) = match client::ask("status") {
                Ok(Reply::Done(payload)) => {
                    let fields = Fields::parse(&payload);
                    let mut map = Map::new();
                    for (k, v) in fields.pairs() {
                        map.insert(k.clone(), Value::String(v.clone()));
                    }
                    (true, Value::Object(map))
                }
                _ => (false, Value::Null),
            };
            json!({
                "running": running,
                "instance": instance,
                "pinyin": file_info(&config.dict_path()),
                "wubi": file_info(&config.wubi_path()),
                "user": file_info(&config.user_path()),
                "english": file_info(&config.english_path()),
                "config": file_info(&pliers_engine::config::config_path()),
            })
        }
        Some(DictKindArg::Pinyin) => file_info(&config.dict_path()),
        Some(DictKindArg::Wubi) => file_info(&config.wubi_path()),
        Some(DictKindArg::English) => file_info(&config.english_path()),
    };
    println!("{}", serde_json::to_string(&output)?);
    Ok(())
}

/// `pliers path [名字] [--json]`
pub fn path_command(args: &PathArgs) -> Result<()> {
    let all = all_paths();
    let what = match args.name.as_deref() {
        Some("dict") => Some("pinyin"),
        other => other,
    };

    if args.json {
        if let Some(target) = what {
            if let Some((name, _, path)) = all.iter().find(|(n, ..)| *n == target) {
                let mut map = Map::new();
                map.insert((*name).to_string(), Value::String(path.display().to_string()));
                println!("{}", serde_json::to_string(&Value::Object(map))?);
                return Ok(());
            }
            return Err(unknown_path_err(target));
        }
        let mut map = Map::new();
        for (name, _, path) in &all {
            map.insert((*name).to_string(), Value::String(path.display().to_string()));
        }
        println!("{}", serde_json::to_string(&Value::Object(map))?);
        return Ok(());
    }

    let Some(target) = what else {
        for (_, label, path) in &all {
            println!("{}", ui::row(label, path.display()));
        }
        return Ok(());
    };
    match all.iter().find(|(name, ..)| *name == target) {
        Some((_, _, path)) => {
            println!("{}", path.display());
            Ok(())
        }
        None => Err(unknown_path_err(target)),
    }
}

pub fn all_paths() -> [(&'static str, &'static str, PathBuf); 9] {
    let config = Config::load().unwrap_or_default();
    [
        ("config", "配置文件", pliers_engine::config::config_path()),
        ("skins", "皮肤目录", pliers_engine::skin::skins_dir()),
        (
            "schemes",
            "方案目录",
            pliers_engine::custom_scheme::schemes_dir(),
        ),
        ("pinyin", "拼音词库", config.dict_path()),
        ("wubi", "码表库", config.wubi_path()),
        ("user", "用户数据", config.user_path()),
        ("english", "英文词表", config.english_path()),
        ("corpus", "语料缓存", dict::corpus_dir()),
        (
            "socket",
            "遥控 socket",
            pliers_wayland::control::socket_path(),
        ),
    ]
}

fn unknown_path_err(what: &str) -> Box<dyn std::error::Error> {
    let names = [
        "config", "skins", "schemes", "pinyin", "wubi", "user", "english", "corpus", "socket",
    ];
    let guess = ui::suggest(what, &names, 2)
        .map(|s| format!("，你是不是想输 `{s}`"))
        .unwrap_or_default();
    format!(
        "不认识的名字 {what:?}{guess}（path 收这些）：\n\
         \x20     config   配置文件\n\
         \x20     skins    自定义皮肤目录（~/.config/pliers/skins）\n\
         \x20     schemes  自定义输入方案目录（~/.config/pliers/schemes）\n\
         \x20     pinyin   拼音词库（pinyin.db；老写法 dict 也认）\n\
         \x20     wubi     码表库（wubi.db，五笔/郑码/仓颉）\n\
         \x20     user     用户数据（选过的词、自己拼的句子；几个库共用这一份）\n\
         \x20     english  英文词表（english.db）\n\
         \x20     corpus   语料缓存（pliers dict build pinyin 下的那六个文件）\n\
         \x20     socket   遥控正在跑的实例用的 socket"
    )
    .into()
}
