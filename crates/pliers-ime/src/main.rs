//! `pliers` 二进制入口：仅负责进程初始化、调用 `pliers-cli` 解析派发，并挂接 Wayland 输入法后端。

use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use pliers_cli::RunArgs;
use pliers_engine::{Config, Engine};
use pliers_wayland::Options;

const SYSTEMD_UNIT: &str = "pliers.service";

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

/// `--replace` 生命周期守卫：启动前停掉线上服务/旧实例，退出后自动拉回先前停掉的 systemd 服务。
struct ReplaceGuard {
    restore_service: bool,
}

impl ReplaceGuard {
    fn acquire(replace: bool, no_restore: bool) -> pliers_cli::Result<Option<Self>> {
        if !replace {
            return Ok(None);
        }

        let sock = pliers_wayland::control::socket_path();
        let mut restore_service = false;

        // 1. 优先处理 systemd user service（防止 Restart= 在替换期间把旧实例重新拉起）
        if is_systemd_service_active() {
            eprintln!("pliers: 检测到运行中的 {SYSTEMD_UNIT}，正在暂时停止 …");
            let status = Command::new("systemctl")
                .args(["--user", "stop", SYSTEMD_UNIT])
                .status()
                .map_err(|e| format!("无法调用 systemctl 停止 {SYSTEMD_UNIT}：{e}"))?;
            if !status.success() {
                return Err(
                    format!("停止 {SYSTEMD_UNIT} 失败（退出码 {:?}）", status.code()).into(),
                );
            }
            wait_socket_released(&sock, Duration::from_secs(3));
            restore_service = !no_restore;
        }

        // 2. 若控制 socket 仍被非 systemd 启动的旧实例占用，发送 `quit` 让它优雅退出
        if socket_is_alive(&sock) {
            eprintln!("pliers: 通知正在运行的旧实例退出 …");
            match pliers_wayland::control::send(&sock, "quit") {
                Ok(reply) if reply.starts_with("OK") => {
                    if !wait_socket_released(&sock, Duration::from_secs(3)) {
                        return Err(format!(
                            "已发送退出指令，但旧实例未在 3 秒内释放 {}",
                            sock.display()
                        )
                        .into());
                    }
                }
                Ok(reply) => {
                    return Err(format!(
                        "旧实例不支持 `quit`（返回：{reply}），请先手动停掉旧进程，之后版本即可直接 `--replace`"
                    )
                    .into());
                }
                Err(_) => {}
            }
        }

        Ok(Some(Self { restore_service }))
    }
}

impl Drop for ReplaceGuard {
    fn drop(&mut self) {
        if !self.restore_service {
            return;
        }
        eprintln!("pliers: 正在恢复 {SYSTEMD_UNIT} …");
        match Command::new("systemctl")
            .args(["--user", "start", SYSTEMD_UNIT])
            .status()
        {
            Ok(status) if status.success() => {}
            Ok(status) => {
                eprintln!(
                    "pliers: 恢复 {SYSTEMD_UNIT} 失败（退出码 {:?}），请手动执行 `systemctl --user start {SYSTEMD_UNIT}`",
                    status.code()
                );
            }
            Err(e) => {
                eprintln!("pliers: 无法调用 systemctl 恢复 {SYSTEMD_UNIT}：{e}");
            }
        }
    }
}

fn is_systemd_service_active() -> bool {
    Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", SYSTEMD_UNIT])
        .status()
        .is_ok_and(|s| s.success())
}

fn socket_is_alive(path: &Path) -> bool {
    path.exists() && UnixStream::connect(path).is_ok()
}

fn wait_socket_released(path: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !socket_is_alive(path) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    !socket_is_alive(path)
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

    // 先校验配置语法，避免配置写错白跑一趟；随后再暂停线上服务，避免 SQLite/seat 锁冲突。
    // 无论下面建引擎失败、正常退出还是 Ctrl+C，`_replace_guard` 都会在 Drop 时自动拉回线上服务。
    let config = Config::load()?;
    let _replace_guard = ReplaceGuard::acquire(args.replace, args.no_restore)?;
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
