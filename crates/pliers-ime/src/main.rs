//! `pliers` 命令行入口：只做进程初始化、全局参数处理、子命令派发与启动输入法。
//!
//! 具体实现按职责拆分在各子模块中：
//! * `args` / `ui` / `pick` / `wizard` —— 参数解析、终端排版与交互组件
//! * `settings` / `config_cmd`        —— 配置元数据、读写与交互式配置面板
//! * `client` / `status` / `doctor`   —— 控制 socket 遥控、状态查看与环境自检
//! * `init` / `fetch` / `dict` / `english` —— 初始化与词库下载/构建
//! * `lookup` / `completions` / `help`     —— 命令行试打、Shell 补全与分级帮助

mod args;
mod client;
mod completions;
mod config_cmd;
mod dict;
mod dict_cmd;
mod doctor;
mod english;
mod fetch;
mod guide;
mod help;
mod init;
mod lookup;
mod pick;
mod scheme_cmd;
mod settings;
mod skin_cmd;
mod status;
mod ui;
mod user_cmd;
mod wizard;

use args::{FlagSpec, Parsed};
use pliers_engine::{Config, Engine};
use pliers_wayland::Options;

fn main() {
    // `pliers status | head` 这种管道用法下，下游关掉管道时安静退出而不是 panic
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    if let Err(error) = run() {
        eprintln!("pliers: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let (args, global) = args::extract_global(raw_args)?;

    // 此时尚未创建任何后台线程，将全局 `--config`/`--socket` 同步到环境变量，
    // 使 `pliers-engine` / `pliers-wayland` 内部所有路径查询与重载保持一致。
    if let Some(path) = global.config {
        // SAFETY: 单线程 main 入口早期阶段，无并发读取环境变量的线程
        unsafe { std::env::set_var("PLIERS_CONFIG", path) };
    }
    if let Some(path) = global.socket {
        // SAFETY: 同上
        unsafe { std::env::set_var("PLIERS_SOCKET", path) };
    }

    match args.first().map(String::as_str) {
        None => start_ime(&[]),
        Some("run") => start_ime(&args[1..]),
        Some(first)
            if first == "--debug"
                || first == "-d"
                || first == "--no-tray"
                || first == "--scale"
                || first.starts_with("--scale=")
                || first == "--font"
                || first.starts_with("--font=") =>
        {
            start_ime(&args)
        }
        Some("--help" | "-h" | "help") => {
            if let Some(sub) = args.get(1) {
                print!("{}", help::subcommand(sub));
            } else {
                print!("{}", help::top());
            }
            Ok(())
        }
        Some("--version" | "-V" | "version") => {
            println!("pliers {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("init") => init::command(&args[1..]),
        // 兼容老写法，不破坏已有脚本与 CI
        Some("--init") => init::legacy_init(&args[1..]),
        Some("--init-config") => {
            let parsed = Parsed::parse(
                &args[1..],
                &[FlagSpec::switch("force", Some('f'))],
                "config init",
            )?;
            if parsed.help {
                print!("{}", help::subcommand("config"));
                return Ok(());
            }
            config_cmd::write_template(parsed.has("force"))
        }
        Some("status") => status::status_command(&args[1..]),
        Some("path") => status::path_command(&args[1..]),
        Some("doctor") => doctor::command(&args[1..]),
        Some("fetch") => fetch::command(&args[1..]),
        Some("update") => fetch::update(&args[1..]),
        Some("build") => dict::build_command(&args[1..]),
        Some("config") => config_cmd::config_command(&args[1..]),
        Some("set") => config_cmd::set_command(&args[1..]),
        Some("scheme") => scheme_cmd::command(&args[1..]),
        Some("skin") => skin_cmd::command(&args[1..]),
        Some("mode") => client::mode_command(&args[1..]),
        Some("toggle") => client::toggle_command(&args[1..]),
        Some("reload") => client::reload_command(&args[1..]),
        Some("lookup") => lookup::command(&args[1..]),
        Some("guide") => guide::command(&args[1..]),
        Some("user") => user_cmd::command(&args[1..]),
        Some("dict") => dict_cmd::command(&args[1..]),
        Some("completions") => completions::command(&args[1..]),
        Some("english") => Err(retired("pliers english", &args[1..])),
        Some(other) => {
            let trimmed = other.trim_start_matches('-');
            let guess = ui::suggest(trimmed, help::VERBS, 2)
                .map(|v| format!("，你是不是想输 `pliers {v}`"))
                .unwrap_or_default();
            Err(
                format!("不认识的命令或参数 {other:?}{guess}（运行 `pliers --help` 查看用法）")
                    .into(),
            )
        }
    }
}

/// 启动 Wayland 输入法（`pliers` 或 `pliers run`）
fn start_ime(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    const SPECS: &[FlagSpec] = &[
        FlagSpec::switch("debug", Some('d')),
        FlagSpec::switch("no-tray", None),
        FlagSpec::value("scale", None),
        FlagSpec::value("font", None),
    ];
    let parsed = Parsed::parse(args, SPECS, "run")?;
    if parsed.help {
        print!("{}", help::subcommand("run"));
        return Ok(());
    }
    parsed.ensure_max_positional(0, "run")?;

    if let Some(scale) = parsed.value("scale") {
        let _: i32 = scale
            .parse()
            .map_err(|_| format!("--scale 需要一个正整数，给的是 {scale:?}"))?;
        // SAFETY: 此时仍在单线程启动阶段
        unsafe { std::env::set_var("PLIERS_SCALE", scale) };
    }
    if let Some(font) = parsed.value("font") {
        // SAFETY: 同上
        unsafe { std::env::set_var("PLIERS_FONT", font) };
    }

    let config = Config::load()?;
    let engine = Engine::from_config(&config)?;

    let options = Options {
        debug: parsed.has("debug") || std::env::var_os("PLIERS_DEBUG").is_some(),
        tray: !parsed.has("no-tray") && std::env::var_os("PLIERS_NO_TRAY").is_none(),
    };

    if options.debug {
        eprintln!(
            "pliers: 方案={} 词库={} 候选最多 {} 个 配置文件={}",
            engine.scheme_name(),
            config.active_dict_path().display(),
            config.dict.max_candidates,
            pliers_engine::config::config_path().display(),
        );
    }

    pliers_wayland::run(config, engine, options)
}

/// 老写法（名词在前）统一成动词在前，给迁移提示
fn retired(name: &str, rest: &[String]) -> Box<dyn std::error::Error> {
    let sub = rest.first().map(String::as_str).unwrap_or("");
    let hint = match (name, sub) {
        ("pliers dict", "build") => "pliers build pinyin",
        ("pliers dict", "path") => "pliers path pinyin",
        ("pliers dict", "") | ("pliers dict", "status") => "pliers status pinyin",
        ("pliers dict", _) => "pliers status pinyin / pliers fetch pinyin / pliers build pinyin",
        ("pliers english", "build") => "pliers build english",
        ("pliers english", "fetch") => "pliers fetch english",
        ("pliers english", "path") => "pliers path english",
        _ => "pliers status english",
    };
    format!(
        "{name} … 改了：命令都是动词在前、种类在后，这条现在写成 `{hint}`\n\
         \x20     看一眼全部：pliers --help"
    )
    .into()
}
