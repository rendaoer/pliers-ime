//! `pliers-cli`：pliers 命令行界面与统一全屏终端交互管理面板。
//!
//! 独立为库 crate，便于与具体平台后端解耦：
//! * 基于 `clap` + `clap_complete` / `clap_complete_nushell` 提供规范参数解析与 Shell 补全；
//! * 基于 `ratatui` + `crossterm` 提供统一的双缓冲全屏 TUI 管理页（`dict` / `config` / `scheme` / `skin` / `user` / `init`）；
//! * 入口二进制（如 `pliers-ime`）只需传入平台输入法启动回调 `run(start_ime)` 即可。

pub mod cli;
mod client;
mod completions;
mod config_cmd;
mod dict;
mod dict_cmd;
mod doctor;
mod english;
mod fetch;
mod guide;
mod init;
mod lookup;
mod scheme_cmd;
mod settings;
mod skin_cmd;
mod status;
mod tui;
mod ui;
mod user_cmd;

use clap::Parser;

pub use cli::RunArgs;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// 供 `examples/dump_tui` 离线渲染 `pliers config` 真实 TUI 预览图使用
#[doc(hidden)]
pub fn preview_config_tui(width: u16, height: u16) -> ratatui::buffer::Buffer {
    let mut cfg = pliers_engine::Config::default();
    let _ = cfg.set("scheme.kind", "double-pinyin");
    let _ = cfg.set("scheme.layout", "flypy");
    cfg.dict.path = "~/.local/share/pliers/pinyin.db".into();
    cfg.dict.user_path = "~/.local/share/pliers/user.db".into();
    cfg.dict.wubi_path = "~/.local/share/pliers/wubi.db".into();
    cfg.english.path = "~/.local/share/pliers/english.db".into();
    let mut fields = client::fields_from_config(&cfg);
    // 公开预览图统一用 `~/` 展示，避免带出本机用户名
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        let payload = [
            "kind",
            "layout",
            "name",
            "sentence",
            "fuzzy",
            "dict_path",
            "user_path",
            "wubi_path",
            "candidates",
            "pool",
            "toggle",
            "page_keys",
            "left_right",
            "start",
            "indicator",
            "chinese_punctuation",
            "predict",
            "learn",
            "bracket_pick",
            "snippets_path",
            "auto_space",
            "calculator",
            "quick_symbol",
            "traditional",
            "capital_english",
            "popup_theme",
            "popup_layout",
            "popup_font",
            "popup_font_size",
            "popup_show_preedit",
            "english",
            "english_limit",
            "english_path",
            "english_extra",
            "english_packs",
            "dict_packs",
        ]
        .into_iter()
        .map(|k| format!("{k}={}", fields.get(k).replace(&home, "~")))
        .collect::<Vec<_>>()
        .join("\t");
        fields = client::Fields::parse(&payload);
    }
    let entries = config_cmd::build_entries(&fields);
    let summary = client::status_summary(&fields);
    let selected = settings::SETTINGS
        .iter()
        .position(|s| s.key == "popup.theme")
        .unwrap_or(0);
    let hotkeys = [tui::Hotkey {
        key: ' ',
        label: "快速切换",
        allow_all: false,
    }];
    let spec = tui::ListPageSpec {
        title: "配置管理",
        subtitle: "配置文件（自动热重载）",
        status_line: &summary,
        list_title: "配置项",
        detail_panel_title: "详情与选项说明",
        feedback: None,
        entries: &entries,
        hotkeys: &hotkeys,
        searchable: true,
        checkbox_style: false,
        enter_label: Some("编辑"),
    };
    tui::render_list_page_buffer(&spec, selected, width, height)
}

/// 解析命令行参数并分发到对应子命令；若需要启动输入法，则调用 `start_ime` 回调。
pub fn run<F>(start_ime: F) -> Result<()>
where
    F: FnOnce(RunArgs) -> Result<()>,
{
    let parsed = cli::Cli::parse();

    // 此时尚未创建后台线程，将全局 `--config` / `--socket` 同步到环境变量，
    // 使 `pliers-engine` / `pliers-wayland` 内部所有路径查询与热重载保持一致。
    if let Some(path) = parsed.config {
        // SAFETY: 单线程 CLI 入口早期阶段，无并发读取环境变量的线程
        unsafe { std::env::set_var("PLIERS_CONFIG", path) };
    }
    if let Some(path) = parsed.socket {
        // SAFETY: 同上
        unsafe { std::env::set_var("PLIERS_SOCKET", path) };
    }

    match parsed.command {
        None => start_ime(parsed.run_opts),
        Some(cli::Command::Run(args)) => start_ime(args),
        Some(cli::Command::Init(args)) => init::command(&args),
        Some(cli::Command::Doctor(args)) => doctor::command(&args),
        Some(cli::Command::Status(args)) => status::status_command(&args),
        Some(cli::Command::Config(args)) => config_cmd::command(&args),
        Some(cli::Command::Scheme(args)) => scheme_cmd::command(&args),
        Some(cli::Command::Skin(args)) => skin_cmd::command(&args),
        Some(cli::Command::Dict(args)) => dict_cmd::command(&args),
        Some(cli::Command::User(args)) => user_cmd::command(&args),
        Some(cli::Command::Path(args)) => status::path_command(&args),
        Some(cli::Command::Mode(args)) => client::mode_command(&args),
        Some(cli::Command::Reload) => client::reload_command(),
        Some(cli::Command::Lookup(args)) => lookup::command(&args),
        Some(cli::Command::Guide(args)) => guide::command(&args),
        Some(cli::Command::Completions(args)) => completions::command(&args),
        Some(cli::Command::Version) => {
            println!("pliers {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    }
}
