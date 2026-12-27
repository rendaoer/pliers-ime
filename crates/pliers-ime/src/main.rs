//! `pliers` 二进制入口：仅负责进程初始化、调用 `pliers-cli` 解析派发，并挂接 Wayland 输入法后端。

use pliers_cli::RunArgs;
use pliers_engine::{Config, Engine};
use pliers_wayland::Options;

fn main() {
    // `pliers status | head` 这种管道用法下，下游关掉管道时安静退出而不是 panic
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    if let Err(error) = pliers_cli::run(start_ime) {
        eprintln!("pliers: {error}");
        std::process::exit(1);
    }
}

/// 启动 Wayland 输入法（`pliers` 或 `pliers run`）
fn start_ime(args: RunArgs) -> pliers_cli::Result<()> {
    if let Some(scale) = args.scale {
        if scale <= 0 {
            return Err(format!("--scale 需要一个正整数，给的是 {scale}").into());
        }
        // SAFETY: 此时仍在单线程启动阶段
        unsafe { std::env::set_var("PLIERS_SCALE", scale.to_string()) };
    }
    if let Some(font) = args.font {
        // SAFETY: 同上
        unsafe { std::env::set_var("PLIERS_FONT", font) };
    }

    let config = Config::load()?;
    let engine = Engine::from_config(&config)?;

    let options = Options {
        debug: args.debug || std::env::var_os("PLIERS_DEBUG").is_some(),
        tray: !args.no_tray && std::env::var_os("PLIERS_NO_TRAY").is_none(),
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
