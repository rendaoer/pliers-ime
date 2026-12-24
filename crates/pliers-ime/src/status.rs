//! `pliers status` 与 `pliers path`：查看运行状态、词库状态和所有文件路径（支持 `--json`）。

use std::path::PathBuf;

use pliers_engine::Config;

use crate::args::{FlagSpec, Parsed};
use crate::client::{self, Fields, Reply};
use crate::{dict, english, help, ui};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// `pliers status [pinyin|wubi|english] [--json]`
pub fn status_command(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("json", Some('j'))];
    let parsed = Parsed::parse(args, SPECS, "status")?;
    if parsed.help {
        print!("{}", help::subcommand("status"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "status")?;
    let json = parsed.has("json");

    if json {
        return status_json(parsed.kind());
    }

    match parsed.kind() {
        "" => {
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
        "pinyin" => dict::report()?,
        "wubi" => dict::wubi_report()?,
        "english" => english::report()?,
        other => return Err(unknown_kind("status", other)),
    }
    Ok(())
}

/// 聚合的 `pliers status` 里要不要带码表库那一块：文件在、或者当前方案就是码表
fn wubi_matters() -> bool {
    dict::wubi_path().exists()
        || matches!(
            Config::load().map(|config| config.scheme),
            Ok(pliers_engine::SchemeConfig::Wubi { .. })
        )
}

/// 正在跑的那个实例看到的现状。没在跑不是错误
fn instance_section() -> Option<Fields> {
    match client::ask("status") {
        Ok(Reply::Done(payload)) => {
            let fields = Fields::parse(&payload);
            println!(
                "{}",
                ui::row(
                    "实例",
                    format!(
                        "{}（socket {}）",
                        ui::good("正在跑"),
                        fields.get("socket")
                    )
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

fn status_json(kind: &str) -> Result<()> {
    let config = Config::load().unwrap_or_default();
    let file_info = |path: &std::path::Path| -> String {
        let meta = std::fs::metadata(path).ok();
        ui::json_object(&[
            ("path", ui::json_str(&path.display().to_string())),
            ("exists", meta.is_some().to_string()),
            (
                "bytes",
                meta.map_or("null".to_string(), |m| m.len().to_string()),
            ),
        ])
    };

    let output = match kind {
        "" => {
            let (running, instance_obj) = match client::ask("status") {
                Ok(Reply::Done(payload)) => {
                    let fields = Fields::parse(&payload);
                    let pairs: Vec<(&str, String)> = fields
                        .pairs()
                        .iter()
                        .map(|(k, v)| (k.as_str(), ui::json_str(v)))
                        .collect();
                    (true, ui::json_object(&pairs))
                }
                _ => (false, "null".to_string()),
            };
            ui::json_object(&[
                ("running", running.to_string()),
                ("instance", instance_obj),
                ("pinyin", file_info(&config.dict_path())),
                ("wubi", file_info(&config.wubi_path())),
                ("user", file_info(&config.user_path())),
                ("english", file_info(&config.english_path())),
                (
                    "config",
                    file_info(&pliers_engine::config::config_path()),
                ),
            ])
        }
        "pinyin" => file_info(&config.dict_path()),
        "wubi" => file_info(&config.wubi_path()),
        "english" => file_info(&config.english_path()),
        other => return Err(unknown_kind("status", other)),
    };
    println!("{output}");
    Ok(())
}

/// `pliers path [名字] [--json]`：文件都在哪。不给名字 = 全列出来，给了 = 只打一行（脚本友好）
pub fn path_command(args: &[String]) -> Result<()> {
    const SPECS: &[FlagSpec] = &[FlagSpec::switch("json", Some('j'))];
    let parsed = Parsed::parse(args, SPECS, "path")?;
    if parsed.help {
        print!("{}", help::subcommand("path"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "path")?;

    let all = all_paths();
    let what = match parsed.kind() {
        "dict" => "pinyin",
        other => other,
    };

    if parsed.has("json") {
        if what.is_empty() {
            let fields: Vec<(&str, String)> = all
                .iter()
                .map(|(name, _, path)| (*name, ui::json_str(&path.display().to_string())))
                .collect();
            println!("{}", ui::json_object(&fields));
            return Ok(());
        }
        if let Some((name, _, path)) = all.iter().find(|(n, ..)| *n == what) {
            println!(
                "{}",
                ui::json_object(&[(*name, ui::json_str(&path.display().to_string()))])
            );
            return Ok(());
        }
        return Err(unknown_path_err(what));
    }

    if what.is_empty() {
        for (_, label, path) in &all {
            println!("{}", ui::row(label, path.display()));
        }
        return Ok(());
    }
    match all.iter().find(|(name, ..)| *name == what) {
        Some((_, _, path)) => {
            println!("{}", path.display());
            Ok(())
        }
        None => Err(unknown_path_err(what)),
    }
}

pub fn all_paths() -> [(&'static str, &'static str, PathBuf); 9] {
    let config = Config::load().unwrap_or_default();
    [
        ("config", "配置文件", pliers_engine::config::config_path()),
        ("skins", "皮肤目录", pliers_engine::skin::skins_dir()),
        ("schemes", "方案目录", pliers_engine::custom_scheme::schemes_dir()),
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
         \x20     corpus   语料缓存（pliers build pinyin 下的那六个文件）\n\
         \x20     socket   遥控正在跑的实例用的 socket"
    )
    .into()
}

/// 种类认不出来时报什么（几个动词共用一份报错样式）
pub fn unknown_kind(verb: &str, what: &str) -> Box<dyn std::error::Error> {
    let guess = ui::suggest(what, &["pinyin", "wubi", "english"], 2)
        .map(|s| format!("，你是不是想输 `{s}`"))
        .unwrap_or_default();
    format!(
        "不认识的种类 {what:?}{guess}（{verb} 收这些）：\n\
         \x20     pinyin   拼音词库（pinyin.db，27 MB，能下载也能自己构建）\n\
         \x20     wubi     码表库（wubi.db，五笔/郑码/仓颉，用自己的码表构建）\n\
         \x20     english  英文词表（english.db，约 500 KB）"
    )
    .into()
}
