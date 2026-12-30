//! `pliers config`：配置查询、修改、编辑与交互式设置面板。

use pliers_engine::Config;
use serde_json::json;

use crate::cli::{ConfigArgs, ConfigSub};
use crate::client::{self, Fields, Reply};
use crate::settings::{self, ValueKind};
use crate::ui;

mod groups;
mod line;
mod manage;

pub(crate) use groups::navigation;
use manage::set_single_interactive;
pub use manage::{build_entries, interactive};
pub(crate) use manage::{page_spec, run_in_session};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// 交互模式改哪儿：跑着的实例，还是配置文件
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Runtime,
    File,
}

impl Target {
    fn label(self) -> &'static str {
        match self {
            Self::Runtime => "运行中实例内存（重启恢复）",
            Self::File => "配置文件（自动热重载）",
        }
    }
}

const ACTIONS: &[(&str, &str, &str)] = &[
    (
        "reload",
        "重新读配置文件",
        "通知运行中的输入法实例立即重新加载 config.toml",
    ),
    (
        "status",
        "刷新当前运行状态",
        "重新向正在运行的实例拉取一次最新运行状态",
    ),
];

pub fn command(args: &ConfigArgs) -> Result<()> {
    match &args.command {
        None => {
            if ui::is_interactive() {
                interactive(Target::File)
            } else {
                config_list(false)
            }
        }
        Some(ConfigSub::Set { key, value, temp }) => {
            let target = if *temp { Target::Runtime } else { Target::File };
            match (key.as_deref(), value.as_deref()) {
                (None, _) => interactive(target),
                (Some(k), None) => set_single_interactive(target, k),
                (Some(k), Some(v)) => match target {
                    Target::File => write_config_setting(k, v),
                    Target::Runtime => {
                        let request = format!("set {k} {v}");
                        let hint =
                            "输入法未运行，不能使用 `--temp`（去掉 `--temp` 可直接写配置文件）";
                        client::remote(&request, hint)
                    }
                },
            }
        }
        Some(ConfigSub::Get { key, json }) => match key.as_deref() {
            None => config_list(*json),
            Some(k) => config_get(k, *json),
        },
        Some(ConfigSub::List { json }) => config_list(*json),
        Some(ConfigSub::Show) => config_show(),
        Some(ConfigSub::Edit) => config_edit(),
        Some(ConfigSub::Init { force }) => write_template(*force),
        Some(ConfigSub::Path) => {
            println!("{}", pliers_engine::config::config_path().display());
            Ok(())
        }
    }
}

fn config_get(key: &str, as_json: bool) -> Result<()> {
    let Some(spec) = settings::find(key) else {
        return Err(settings::with_key_hint(format!("不认识的配置项 {key:?}"), key).into());
    };
    let config = read_config()?;
    let value = spec.value_from_config(&config);
    if as_json {
        println!(
            "{}",
            serde_json::to_string(&json!({ "key": spec.key, "value": value }))?
        );
    } else {
        println!("{value}");
    }
    Ok(())
}

fn config_list(as_json: bool) -> Result<()> {
    let config = read_config()?;
    if as_json {
        let items: Vec<_> = settings::SETTINGS
            .iter()
            .map(|spec| {
                let value = spec.value_from_config(&config);
                let choices = match spec.kind {
                    ValueKind::Choice(opts) => Some(opts),
                    ValueKind::Text => None,
                };
                json!({
                    "key": spec.key,
                    "label": spec.label,
                    "group": spec.group,
                    "value": value,
                    "choices": choices,
                    "description": spec.desc,
                })
            })
            .collect();
        println!("{}", serde_json::to_string(&items)?);
        return Ok(());
    }

    const GROUPS: &[&str] = &["方案", "词库", "习惯", "英文", "外观"];
    for (idx, group) in GROUPS.iter().enumerate() {
        if idx > 0 {
            println!();
        }
        println!("{}", ui::heading(group));
        for spec in settings::SETTINGS.iter().filter(|s| s.group == *group) {
            let raw = spec.value_from_config(&config);
            let value_col = if raw.is_empty() {
                ui::dim(ui::pad("—", 18))
            } else {
                ui::pad(&raw, 18)
            };
            println!(
                "  {}  {}  {}",
                ui::command(ui::pad(spec.key, 28)),
                value_col,
                ui::dim(spec.desc)
            );
        }
    }
    Ok(())
}

fn config_show() -> Result<()> {
    let path = pliers_engine::config::config_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            print!("{text}");
            if !text.ends_with('\n') {
                println!();
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!(
                "配置文件尚不存在（当前全部使用内置默认值）。\n生成模板：{}",
                ui::command("pliers config init")
            );
            Ok(())
        }
        Err(e) => Err(format!("读取 {} 失败：{e}", path.display()).into()),
    }
}

fn config_edit() -> Result<()> {
    let path = pliers_engine::config::config_path();
    if pliers_engine::config::config_is_read_only(&path) {
        return Err(format!(
            "{} 是只读文件（可能是 Nix/Hjem 声明式生成的符号链接），无法直接编辑。\n\
             临时调试请用：`pliers config` 或 `pliers config set <项> <值> --temp`",
            path.display()
        )
        .into());
    }
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, pliers_engine::EXAMPLE_CONFIG)?;
        println!("{} 还不存在，先写了一份带注释的模板", path.display());
    }
    let editor = pick_editor();
    let status = std::process::Command::new(&editor).arg(&path).status()?;
    if !status.success() {
        return Err(format!("{editor} 退出了（{status}）").into());
    }
    match client::ask("reload") {
        Ok(Reply::Done(payload)) => {
            let fields = Fields::parse(&payload);
            println!(
                "{} 正在跑的实例已重读：{}",
                ui::good("✓"),
                client::status_summary(&fields)
            );
        }
        Ok(Reply::Failed(msg)) => {
            println!("{} 配置文件已保存，但实例重读失败：{msg}", ui::warn("!"));
        }
        Err(_) => println!("已保存（没有运行中的实例，下次启动生效）"),
    }
    Ok(())
}

/// 优先 `$VISUAL` → `$EDITOR` → `hx` → `vi`
pub fn pick_editor() -> String {
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            return val;
        }
    }
    if std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|dir| dir.join("hx").is_file()))
    {
        return "hx".to_string();
    }
    "vi".to_string()
}

pub fn write_template(force: bool) -> Result<()> {
    let path = pliers_engine::config::config_path();
    if path.exists() && !force {
        println!("配置文件已存在：{}（加 --force 可覆盖）", path.display());
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, pliers_engine::EXAMPLE_CONFIG)?;
    println!("{} 已生成配置模板：{}", ui::good("✓"), path.display());
    Ok(())
}

pub(super) fn write_config_setting(key: &str, value: &str) -> Result<()> {
    let path = pliers_engine::config::config_path();
    if pliers_engine::config::config_is_read_only(&path) {
        return match client::ask(&format!("set {key} {value}")) {
            Ok(Reply::Done(payload)) => {
                let fresh = Fields::parse(&payload);
                println!(
                    "{} {} 是只读文件，未落盘（重启后恢复）",
                    ui::warn("!"),
                    path.display()
                );
                let changed = fresh.get("changed");
                if !changed.is_empty() {
                    println!("{} 已改内存：{changed}", ui::good("✓"));
                } else {
                    println!("{} 已改内存：{key} = {value}", ui::good("✓"));
                }
                Ok(())
            }
            Ok(Reply::Failed(msg)) => Err(format!("没改成：{msg}").into()),
            Err(_) => Err(format!(
                "{} 是只读文件（可能是 Nix/Hjem 管理的符号链接），无法落盘，且没有运行中的实例可改内存。",
                path.display()
            )
            .into()),
        };
    }
    pliers_engine::config::write_setting(&path, key, value)
        .map_err(|e| settings::with_key_hint(e, key))?;
    println!("{} 已写入：{} = {}", ui::good("✓"), key, value);
    match client::ask("reload") {
        Ok(Reply::Done(payload)) => {
            let fields = Fields::parse(&payload);
            println!("  已热重载：{}", client::status_summary(&fields));
        }
        Ok(Reply::Failed(message)) => println!("  {} 热重载失败：{message}", ui::warn("!")),
        Err(_) => {}
    }
    Ok(())
}

pub fn read_config() -> Result<Config> {
    let path = pliers_engine::config::config_path();
    if !path.exists() {
        return Ok(Config::default());
    }
    let text = std::fs::read_to_string(&path)?;
    Config::parse(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAYLOAD: &str = concat!(
        "kind=double-pinyin\tlayout=flypy\tname=\tsentence=true\t",
        "dict=/home/dao/.local/share/pliers/pinyin.db（131 MB）\t",
        "dict_path=/home/dao/.local/share/pliers/pinyin.db\t",
        "candidates=9\tpool=90\ttoggle=ctrl+space\tstart=chinese\tindicator=true\t",
        "chinese_punctuation=true\tenglish=true\tenglish_limit=5\tenglish_path=\t",
        "mode=中\tconfig=/home/dao/.config/pliers/config.toml",
    );

    #[test]
    fn 菜单列出所有项并带详情说明() {
        let fields = Fields::parse(PAYLOAD);
        let items = build_entries(&fields);
        assert_eq!(items.len(), settings::SETTINGS.len() + ACTIONS.len());
        assert_eq!(items[0].label, "输入方案");
        assert_eq!(items[0].badge, "双拼");
        assert!(items[0].search_text.contains("scheme.kind"));
        assert!(!items[0].detail_lines.is_empty());
        assert_eq!(items[settings::SETTINGS.len()].label, "重新读配置文件");
    }

    #[test]
    fn 开关类显示成开和关() {
        let fields = Fields::parse(PAYLOAD);
        let sentence = build_entries(&fields)
            .into_iter()
            .find(|item| item.label == "整句候选")
            .expect("菜单里该有整句候选");
        assert_eq!(sentence.badge, "开");
        assert_eq!(sentence.summary, "整句拼词候选");
    }
}
