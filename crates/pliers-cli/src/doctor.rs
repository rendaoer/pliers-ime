//! `pliers doctor [--json] [--no-fix]`：不碰合成器、不抢键盘的环境自检。

use std::path::Path;

use pliers_engine::Config;
use serde_json::json;

use crate::cli::DoctorArgs;
use crate::client::{self, Fields, Reply};
use crate::{tui, ui};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Ok,
    Warn,
    Fail,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Fail => "fail",
        }
    }
}

struct CheckItem {
    level: Level,
    label: &'static str,
    detail: String,
    hint: Option<String>,
}

pub fn command(args: &DoctorArgs) -> Result<()> {
    let report = collect();

    if args.json {
        print_json(&report)?;
        if report.hard > 0 {
            return Err(format!("自检发现 {} 个问题", report.hard).into());
        }
        return Ok(());
    }

    print_human(&report);
    if report.hard > 0 {
        if !args.no_fix {
            offer_fix()?;
        }
        return Err(format!("自检发现 {} 个问题（上面标 ✗ 的）", report.hard).into());
    }
    if report.soft > 0 {
        println!("{}", ui::good("能用 —— 标 ! 的只是提醒，不影响打字。"));
    } else {
        println!("{}", ui::good("都好，直接 pliers 就能开始打字。"));
    }
    Ok(())
}

fn offer_fix() -> Result<()> {
    if !ui::is_interactive() {
        return Ok(());
    }
    let config = Config::load().unwrap_or_default();
    let is_wubi = matches!(config.scheme, pliers_engine::SchemeConfig::Wubi { .. });
    if is_wubi || config.active_dict_path().exists() || !config.active_pinyin_packs().is_empty() {
        return Ok(());
    }
    if tui::confirm_once(
        "缺少中文词库",
        "当前尚未安装任何拼音词库或分类词包。\n是否现在下载安装默认的万象现代全量词库（cn-wanxiang）？",
        false,
        true,
    )? {
        crate::dict_cmd::install_pack_for_init(&config, "cn-wanxiang", false, false, None)?;
    }
    Ok(())
}

struct Report {
    items: Vec<CheckItem>,
    overrides: Vec<&'static str>,
    hard: usize,
    soft: usize,
}

fn collect() -> Report {
    let mut items = Vec::new();
    let mut hard = 0usize;
    let mut soft = 0usize;
    let mut push = |level: Level, label: &'static str, detail: String, hint: Option<String>| {
        match level {
            Level::Warn => soft += 1,
            Level::Fail => hard += 1,
            Level::Ok => {}
        }
        items.push(CheckItem {
            level,
            label,
            detail,
            hint,
        });
    };

    let running = match client::ask("status") {
        Ok(Reply::Done(payload)) => Some(Fields::parse(&payload)),
        Ok(Reply::Failed(message)) => {
            push(
                Level::Fail,
                "实例",
                format!("回话了，但说不行：{message}"),
                None,
            );
            None
        }
        Err(_) => None,
    };

    // ---- 配置文件 ----
    let config = match Config::load() {
        Ok(config) => {
            push(
                Level::Ok,
                "配置文件",
                format!(
                    "{}（{}）",
                    pliers_engine::config::config_path().display(),
                    scheme_label(&config)
                ),
                None,
            );
            Some(config)
        }
        Err(e) => {
            push(
                Level::Fail,
                "配置文件",
                format!("读不了：{e}"),
                Some(format!(
                    "用默认值也能跑，或者 {} 重写一份模板",
                    ui::command("pliers config init --force")
                )),
            );
            None
        }
    };

    // ---- 候选框皮肤 ----
    if let Some(cfg) = &config {
        match cfg.resolve_skin() {
            Ok(skin) => push(
                Level::Ok,
                "候选框皮肤",
                format!("{}（{}）", skin.name, skin.layout.as_str()),
                None,
            ),
            Err(e) => push(
                Level::Fail,
                "候选框皮肤",
                format!("加载失败：{e}"),
                Some(format!(
                    "切换内置皮肤：{}",
                    ui::command("pliers skin use dark")
                )),
            ),
        }
    }

    // ---- 当前方案用的词库 ----
    let standalone_custom = match config.as_ref().map(|c| &c.scheme) {
        Some(pliers_engine::SchemeConfig::Custom { name }) => {
            match pliers_engine::custom_scheme::load(name) {
                Ok((file, path)) if file.is_standalone_table(&path) => {
                    push(
                        Level::Ok,
                        "自定义方案",
                        format!(
                            "{}（独立码表，{}）",
                            file.effective_label(name),
                            path.display()
                        ),
                        None,
                    );
                    true
                }
                Ok(_) => false,
                Err(e) => {
                    push(Level::Fail, "自定义方案", e, None);
                    true
                }
            }
        }
        _ => false,
    };
    let is_wubi = matches!(
        config.as_ref().map(|config| &config.scheme),
        Some(pliers_engine::SchemeConfig::Wubi { .. })
    );
    let dict_label = if is_wubi { "码表库" } else { "拼音词库" };
    let dict_install = if is_wubi {
        "pliers dict build wubi <码表.txt>"
    } else {
        "pliers dict"
    };
    let dict_path = config
        .as_ref()
        .map(|config| config.active_dict_path())
        .unwrap_or_else(pliers_engine::config::default_dict_path);
    let active_cn_packs = config
        .as_ref()
        .map(|cfg| cfg.active_pinyin_packs())
        .unwrap_or_default();

    if !standalone_custom {
        if !is_wubi && !active_cn_packs.is_empty() {
            let names: Vec<String> = active_cn_packs
                .iter()
                .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_string))
                .collect();
            push(
                Level::Ok,
                dict_label,
                format!("已启用 {} 个分类词包（{}）", names.len(), names.join("、")),
                None,
            );
        } else {
            match std::fs::metadata(&dict_path) {
                Err(_) => push(
                    Level::Fail,
                    dict_label,
                    format!("{}（还没有）", dict_path.display()),
                    Some(format!(
                        "装一份：{}",
                        ui::command(if is_wubi { dict_install } else { "pliers init" })
                    )),
                ),
                Ok(meta) => {
                    let size = ui::human_size(meta.len());
                    if running.is_some() {
                        push(
                            Level::Ok,
                            dict_label,
                            format!("{}（{size}，实例正在用）", dict_path.display()),
                            None,
                        );
                    } else {
                        let user = config
                            .as_ref()
                            .map(|config| config.user_path())
                            .unwrap_or_else(pliers_engine::config::default_user_path);
                        match pliers_engine::Dict::open(&dict_path, &user)
                            .and_then(|dict| dict.stats())
                        {
                            Ok(stats) => push(
                                Level::Ok,
                                dict_label,
                                format!("{}（{size}，{} 条）", dict_path.display(), stats.words),
                                None,
                            ),
                            Err(e) => push(
                                Level::Fail,
                                dict_label,
                                format!("{}（{size}，但打不开：{e}）", dict_path.display()),
                                Some(format!("重新装：{}", ui::command(dict_install))),
                            ),
                        }
                    }
                }
            }
        }
    }

    // ---- 英文词表 ----
    let english = config
        .as_ref()
        .map(|config| config.english_path())
        .unwrap_or_else(pliers_engine::config::default_english_path);
    if english.exists() {
        match pliers_engine::english::read_db(&english) {
            Ok(words) => push(
                Level::Ok,
                "英文词表",
                format!("{}（{} 个词）", english.display(), words.len()),
                None,
            ),
            Err(e) => push(
                Level::Warn,
                "英文词表",
                format!("{}（读不了：{e}；会用内置那份兜底）", english.display()),
                None,
            ),
        }
    } else {
        push(
            Level::Warn,
            "英文词表",
            format!(
                "{}（还没装，先用内置兜底；{} 可以装一份）",
                english.display(),
                ui::command("pliers dict install en-common")
            ),
            None,
        );
    }

    // ---- 候选框字体 ----
    let painter = pliers_popup::Painter::new();
    match (painter.font_name(), painter.covers_chinese()) {
        (Some(name), true) => push(Level::Ok, "候选框字体", name.to_string(), None),
        (Some(name), false) => push(
            Level::Fail,
            "候选框字体",
            format!("{name}（没有中文字形）"),
            Some(format!(
                "装个中文字体（如 noto-fonts-cjk），或者用 {} 指定一套",
                ui::command("pliers --font /path/to/font.ttc")
            )),
        ),
        (None, _) => push(
            Level::Fail,
            "候选框字体",
            "一套都没找到，候选框会是空框".to_string(),
            Some(format!(
                "装个中文字体（如 noto-fonts-cjk），或者用 {} 指定一套",
                ui::command("pliers --font /path/to/font.ttc")
            )),
        ),
    }

    // ---- Wayland ----
    match std::env::var_os("WAYLAND_DISPLAY") {
        Some(display) => {
            let display = Path::new(&display);
            let socket = if display.is_absolute() {
                display.to_path_buf()
            } else {
                std::env::var_os("XDG_RUNTIME_DIR")
                    .map(|dir| Path::new(&dir).join(display))
                    .unwrap_or_else(|| display.to_path_buf())
            };
            if socket.exists() {
                push(
                    Level::Ok,
                    "Wayland",
                    format!("{}（{}）", display.display(), socket.display()),
                    None,
                );
            } else {
                push(
                    Level::Fail,
                    "Wayland",
                    format!(
                        "WAYLAND_DISPLAY={}，但 socket 不在：{}",
                        display.display(),
                        socket.display()
                    ),
                    Some("不在 Wayland 会话里？".to_string()),
                );
            }
        }
        None => push(
            Level::Fail,
            "Wayland",
            "没有 WAYLAND_DISPLAY —— 这个输入法只跑在 Wayland 下".to_string(),
            Some("在图形会话的终端里运行它".to_string()),
        ),
    }

    // ---- 合成器协议 ----
    match pliers_wayland::probe() {
        Ok(protocols) => {
            let mut missing = Vec::new();
            if !protocols.seat {
                missing.push("wl_seat");
            }
            if !protocols.input_method {
                missing.push("zwp_input_method_manager_v2");
            }
            if !protocols.virtual_keyboard {
                missing.push("zwp_virtual_keyboard_manager_v1");
            }
            if missing.is_empty() {
                push(
                    Level::Ok,
                    "合成器协议",
                    format!(
                        "input_method / virtual_keyboard / seat{}",
                        if protocols.text_input {
                            ""
                        } else {
                            "（没有 text-input，应用那边可能收不到焦点）"
                        }
                    ),
                    None,
                );
            } else {
                push(
                    Level::Fail,
                    "合成器协议",
                    format!("缺 {} —— 这个合成器不支持外挂式输入法", missing.join("、")),
                    Some(
                        "换 niri / sway / hyprland 这类支持 zwp_input_method_v2 的合成器"
                            .to_string(),
                    ),
                );
            }
        }
        Err(e) => push(
            Level::Warn,
            "合成器协议",
            format!("探测失败，跳过：{e}"),
            Some("（现在没在 Wayland 会话里，或者合成器不让连）".to_string()),
        ),
    }

    // ---- 下载 / 解压工具 ----
    let curl = tool_exists("curl");
    let wget = tool_exists("wget");
    if curl || wget {
        let mut tools = Vec::new();
        if curl {
            tools.push("curl");
        }
        if wget {
            tools.push("wget");
        }
        push(Level::Ok, "下载工具", tools.join("、"), None);
    } else {
        push(
            Level::Fail,
            "下载工具",
            "curl 和 wget 都没有，装不了词库".to_string(),
            Some(format!(
                "Arch: {}  Debian: {}",
                ui::command("sudo pacman -S curl"),
                ui::command("sudo apt install curl")
            )),
        );
    }
    if tool_exists("zstd") {
        push(Level::Ok, "解压工具", "zstd".to_string(), None);
    } else {
        push(
            Level::Warn,
            "解压工具",
            "没装 zstd，下载的 .zst 词库解不开".to_string(),
            Some(format!(
                "Arch: {}  Debian: {}",
                ui::command("sudo pacman -S zstd"),
                ui::command("sudo apt install zstd")
            )),
        );
    }

    // ---- 实例 ----
    match &running {
        Some(fields) => push(
            Level::Ok,
            "实例",
            format!("正在跑（socket {}）", fields.get("socket")),
            None,
        ),
        None => push(
            Level::Warn,
            "实例",
            format!("没在跑（正常，用的时候再起：{}）", ui::command("pliers")),
            None,
        ),
    }

    let overrides = [
        "PLIERS_CONFIG",
        "PLIERS_PINYIN",
        "PLIERS_WUBI",
        "PLIERS_ENGLISH",
        "PLIERS_USER_DB",
        "PLIERS_SOCKET",
        "PLIERS_FONT",
    ]
    .into_iter()
    .filter(|name| std::env::var_os(name).is_some())
    .collect();

    Report {
        items,
        overrides,
        hard,
        soft,
    }
}

fn print_human(report: &Report) {
    println!(
        "{}",
        ui::heading(format!("pliers {} 自检", env!("CARGO_PKG_VERSION")))
    );
    println!();
    for item in &report.items {
        let mark = match item.level {
            Level::Ok => ui::good("✓"),
            Level::Warn => ui::warn("!"),
            Level::Fail => ui::bad("✗"),
        };
        println!(
            "  {mark} {} {}",
            ui::style(ui::pad(item.label, 12), "2"),
            item.detail
        );
        if let Some(hint) = &item.hint {
            println!("{}{hint}", " ".repeat(17));
        }
    }
    if !report.overrides.is_empty() {
        println!();
        println!(
            "{}",
            ui::dim(format!(
                "注意：这些环境变量正覆盖默认值：{}",
                report.overrides.join("、")
            ))
        );
    }
    println!();
}

fn print_json(report: &Report) -> Result<()> {
    let checks: Vec<_> = report
        .items
        .iter()
        .map(|item| {
            json!({
                "label": item.label,
                "level": item.level.as_str(),
                "detail": item.detail,
            })
        })
        .collect();
    let out = json!({
        "ok": report.hard == 0,
        "failures": report.hard,
        "warnings": report.soft,
        "checks": checks,
        "env_overrides": report.overrides,
    });
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}

fn scheme_label(config: &Config) -> &'static str {
    match &config.scheme {
        pliers_engine::SchemeConfig::FullPinyin { .. } => "全拼",
        pliers_engine::SchemeConfig::DoublePinyin { .. } => "双拼",
        pliers_engine::SchemeConfig::Wubi { .. } => "码表",
        pliers_engine::SchemeConfig::Custom { .. } => "自定义",
    }
}

fn tool_exists(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
}
