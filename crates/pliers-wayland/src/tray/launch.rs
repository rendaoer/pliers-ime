//! 从托盘右键菜单拉起终端运行全屏交互管理面板（`pliers config` / `pliers dict` 等）。
//!
//! DBusMenu 托盘菜单天生每点击一项就会关闭，不适合连续调整多项配置；
//! 因此托盘只保留极简的高频开关，复杂与连续配置统一交给独立终端里的全屏 TUI 面板。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 常见终端模拟器按 Wayland 生态优先顺序排列
const FALLBACK_TERMINALS: &[&str] = &[
    "ghostty",
    "foot",
    "kitty",
    "alacritty",
    "wezterm",
    "rio",
    "konsole",
    "gnome-terminal",
    "xterm",
];

/// 在后台线程中拉起终端运行当前 `pliers` 可执行文件的指定子命令（如 `["config"]` / `["dict"]`）。
///
/// 会透传当前实例的控制 socket 路径（`--socket`），确保连上正在运行的同一个实例。
pub(super) fn open_panel(socket: PathBuf, title: &'static str, subcommand: &'static str) {
    std::thread::spawn(move || {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pliers"));
        let args = vec![
            "--socket".to_string(),
            socket.to_string_lossy().into_owned(),
            subcommand.to_string(),
        ];
        if let Some((program, argv)) = resolve_terminal_command(title, &exe, &args) {
            let result = Command::new(&program)
                .args(&argv)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            if let Err(e) = result {
                eprintln!("pliers: 启动配置面板终端 {program} 失败：{e}");
            }
        } else {
            eprintln!(
                "pliers: 找不到可用的终端模拟器，请设置 PLIERS_TERMINAL 或在终端直接运行 `pliers {subcommand}`"
            );
        }
    });
}

/// 按优先级解析要执行的 `(终端程序, 参数列表)`：
/// 1. `$PLIERS_TERMINAL`（用户显式指定）
/// 2. `xdg-terminal-exec`（Freedesktop 默认终端标准，自动适配各类 Wayland 终端）
/// 3. `$TERMINAL`
/// 4. 常见 Wayland / Linux 终端（ghostty / foot / kitty / alacritty / wezterm …）
pub(super) fn resolve_terminal_command(
    title: &str,
    exe: &Path,
    pliers_args: &[String],
) -> Option<(String, Vec<String>)> {
    if let Ok(custom) = std::env::var("PLIERS_TERMINAL") {
        let custom = custom.trim();
        if !custom.is_empty() {
            return Some(build_terminal_invocation(custom, title, exe, pliers_args));
        }
    }

    if command_exists("xdg-terminal-exec") {
        return Some(build_terminal_invocation(
            "xdg-terminal-exec",
            title,
            exe,
            pliers_args,
        ));
    }

    if let Ok(term) = std::env::var("TERMINAL") {
        let term = term.trim();
        if !term.is_empty() {
            let (prog, _) = split_terminal_spec(term);
            if command_exists(&prog) {
                return Some(build_terminal_invocation(term, title, exe, pliers_args));
            }
        }
    }

    for &term in FALLBACK_TERMINALS {
        if command_exists(term) {
            return Some(build_terminal_invocation(term, title, exe, pliers_args));
        }
    }
    None
}

/// 拆分 `$PLIERS_TERMINAL` / `$TERMINAL` 中的可执行文件与前置参数：
/// 若整串本身就是一个存在的文件路径（如路径含空格），保持整串不拆；
/// 否则按空白拆分首词为程序名，其余作为前置参数（如 `ghostty --font-size=13`）。
fn split_terminal_spec(spec: &str) -> (String, Vec<String>) {
    let trimmed = spec.trim();
    if Path::new(trimmed).is_file() {
        return (trimmed.to_string(), Vec::new());
    }
    let mut parts = trimmed.split_whitespace();
    let program = parts.next().unwrap_or(trimmed).to_string();
    let extra = parts.map(str::to_string).collect();
    (program, extra)
}

/// 按目标终端惯例组装 `(program, args)`
pub(super) fn build_terminal_invocation(
    terminal: &str,
    title: &str,
    exe: &Path,
    pliers_args: &[String],
) -> (String, Vec<String>) {
    let (program, extra_args) = split_terminal_spec(terminal);
    let exe_str = exe.to_string_lossy().into_owned();
    let base = Path::new(&program)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(program.as_str());

    let mut argv: Vec<String> = extra_args;
    let defaults: Vec<String> = match base {
        "xdg-terminal-exec" => vec![
            "--app-id=pliers-tui".into(),
            format!("--title={title}"),
            "--".into(),
        ],
        "foot" => vec!["-a".into(), "pliers-tui".into(), "-T".into(), title.into()],
        "kitty" => vec![
            "--class".into(),
            "pliers-tui".into(),
            "--title".into(),
            title.into(),
        ],
        "alacritty" => vec![
            "--class".into(),
            "pliers-tui".into(),
            "--title".into(),
            title.into(),
            "-e".into(),
        ],
        "wezterm" => {
            if argv.iter().any(|a| a == "start") {
                vec!["--class".into(), "pliers-tui".into(), "--".into()]
            } else {
                vec![
                    "start".into(),
                    "--class".into(),
                    "pliers-tui".into(),
                    "--".into(),
                ]
            }
        }
        "gnome-terminal" => vec!["--title".into(), title.into(), "--".into()],
        "ghostty" | "rio" | "konsole" | "xterm" => vec!["-e".into()],
        _ => vec!["-e".into()],
    };
    argv.extend(defaults);
    argv.push(exe_str);
    argv.extend(pliers_args.iter().cloned());
    (program, argv)
}

fn command_exists(program: &str) -> bool {
    let path = Path::new(program);
    if path.components().count() > 1 {
        return path.is_file();
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| dir.join(program).is_file())
}
