//! Wayland 协议层：以"输入法"的身份连上合成器，抓键盘，把 `pliers-engine` 的决定变成
//! 协议请求。
//!
//! 一共用四个协议：
//!
//! * `zwp_input_method_manager_v2` / `zwp_input_method_v2`
//!   注册成输入法；输入框获得焦点时收到 `activate`
//! * `zwp_input_method_keyboard_grab_v2`
//!   抓键盘：抓到手之后所有按键先送到我们这里，合成器不再自己处理
//! * `zwp_virtual_keyboard_v1`
//!   虚拟键盘：不归我们管的按键，用它原样发回给应用
//! * `zwp_input_popup_surface_v2` + `wl_shm`
//!   候选框：自己往共享内存画像素，位置交给合成器；画什么在 `pliers-popup` 里
//! * `wl_output`
//!   只为了问一句"屏幕缩放多少"：1.5x/2x 的屏幕得按倍数多画几倍像素，不然字是糊的

pub mod control;
mod keyboard;
mod poll;
mod popup;
mod repeat;
mod signal;
pub mod theme;
pub mod tray;
mod watch;

mod command;
mod dispatch;
mod state;
use std::error::Error;
use std::os::fd::AsRawFd;

use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, QueueHandle};

use control::Control;
use pliers_engine::skin::SystemColorScheme;
use pliers_engine::{Config, Engine};
use pliers_popup::Painter;
use state::State;

/// keysym 常量留给引擎用，这里重导出一份方便主程序看
pub use pliers_engine;

/// `zwp_virtual_keyboard_v1.keymap` 的 format：1 = XKB_KEYMAP_FORMAT_TEXT_V1
const KEYMAP_FORMAT_XKB_V1: u32 = 1;
/// `zwp_text_input_v3.content_hint` 隐私相关位掩码（0x40 = hidden_text，0x80 = sensitive_data）
const CONTENT_HINT_SENSITIVE_MASK: u32 = 0x40 | 0x80;
/// `zwp_text_input_v3.content_purpose` 枚举值
const CONTENT_PURPOSE_DIGITS: u32 = 2;
const CONTENT_PURPOSE_NUMBER: u32 = 3;
const CONTENT_PURPOSE_URL: u32 = 6;
const CONTENT_PURPOSE_EMAIL: u32 = 7;
const CONTENT_PURPOSE_PASSWORD: u32 = 8;
const CONTENT_PURPOSE_PIN: u32 = 9;
const CONTENT_PURPOSE_TERMINAL: u32 = 12;

/// 是否为密码或 PIN 输入框：所有按键直接透传给应用，绝不组词也不记录
const fn is_password_purpose(purpose: u32) -> bool {
    matches!(purpose, CONTENT_PURPOSE_PASSWORD | CONTENT_PURPOSE_PIN)
}

/// 是否为天然偏英文/数字/命令的标准输入框（URL 栏 / 邮箱 / 数字 / 终端）：
/// 开启 `engine.auto_english_purpose` 时自动临时切换为英文模式，离开后恢复
const fn is_english_purpose(purpose: u32) -> bool {
    matches!(
        purpose,
        CONTENT_PURPOSE_DIGITS
            | CONTENT_PURPOSE_NUMBER
            | CONTENT_PURPOSE_URL
            | CONTENT_PURPOSE_EMAIL
            | CONTENT_PURPOSE_TERMINAL
    )
}

/// 是否为敏感输入框（无痕/隐私窗口的 `sensitive_data`、`hidden_text`，或密码/PIN 框）：
/// 不允许写入 `user.db`，也不留存跨框上文
const fn is_sensitive_content(hint: u32, purpose: u32) -> bool {
    (hint & CONTENT_HINT_SENSITIVE_MASK) != 0 || is_password_purpose(purpose)
}

/// 启动参数
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// 把每个按键的判定过程打到 stderr（也可以直接设环境变量 PLIERS_DEBUG=1）
    pub debug: bool,
    /// 要不要在桌面托盘里放一个「中」/「英」图标（StatusNotifierItem）
    pub tray: bool,
}

/// `pliers doctor` 想知道的：合成器到底给不给这些协议
#[derive(Debug, Clone, Default)]
pub struct Protocols {
    /// `zwp_input_method_manager_v2` —— 没有它，这个输入法根本注册不进去
    pub input_method: bool,
    /// `zwp_virtual_keyboard_manager_v1` —— 没有它，不归输入法管的按键转发不回去
    pub virtual_keyboard: bool,
    /// `zwp_text_input_manager_v3` —— 应用那一侧要用的（有它才可能收到输入框焦点）
    pub text_input: bool,
    pub seat: bool,
}

/// 只连上去数一遍全局对象，然后**马上断开**。
///
/// 不注册输入法、不抓键盘、不建 surface —— 所以正在打字的实例不会被顶掉。
/// 这是 `pliers doctor` 用的：合成器少了哪个协议，一眼就能看出来
pub fn probe() -> Result<Protocols, Box<dyn Error>> {
    let conn = Connection::connect_to_env()?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut state = Probe::default();
    queue.roundtrip(&mut state)?;
    let has = |name: &str| state.globals.iter().any(|global| global == name);
    Ok(Protocols {
        input_method: has("zwp_input_method_manager_v2"),
        virtual_keyboard: has("zwp_virtual_keyboard_manager_v1"),
        text_input: has("zwp_text_input_manager_v3") || has("zwp_text_input_manager_v2"),
        seat: has("wl_seat"),
    })
}

/// [`probe`] 用的空壳：只把 registry 的 global 名字记下来
#[derive(Default)]
struct Probe {
    globals: Vec<String>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Probe {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { interface, .. } = event {
            state.globals.push(interface);
        }
    }
}

/// 起一个输入法，一直跑到合成器把协议收回去为止
///
/// `config` 也留一份在手里：`pliers set ...` / `pliers reload` 改的就是它，
/// 改完按它重建引擎（见 [`State::apply_config`]）
pub fn run(config: Config, engine: Engine, options: Options) -> Result<(), Box<dyn Error>> {
    let debug = options.debug || std::env::var_os("PLIERS_DEBUG").is_some();

    let conn = Connection::connect_to_env()?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let theme_watcher = theme::Watcher::start(debug);
    let system_theme = theme_watcher
        .as_ref()
        .map_or(SystemColorScheme::Light, theme::Watcher::current);
    let skin = config.resolve_skin_for(system_theme).unwrap_or_default();
    let config_stamp = watch_stamp(&config);
    let file_watcher = watch::FileWatcher::start(&config.watched_paths(), debug);
    // 找字体要扫系统字体目录（几十毫秒），放启动时做，别卡在第一次敲键上
    let painter = Painter::from_skin(skin);
    let mut engine = engine;
    engine.set_glyph_filter(painter.glyph_checker());
    let mut state = State {
        config_stamp,
        file_watcher,
        engine: Some(engine),
        config,
        control: bind_control(),
        system_theme,
        theme_watcher,
        debug,
        painter: Some(painter),
        // 一般不用管缩放（问合成器就知道了），调试的时候可以用它强制指定
        scale_override: std::env::var("PLIERS_SCALE")
            .ok()
            .and_then(|value| value.parse().ok()),
        ..State::default()
    };

    // 第一次往返：拿回全局对象列表（wl_registry 的 global 事件）
    conn.display().get_registry(&qh, ());
    queue.roundtrip(&mut state)?;

    let im_manager = state
        .im_manager
        .take()
        .ok_or("合成器不支持 zwp_input_method_manager_v2")?;
    let vk_manager = state
        .vk_manager
        .take()
        .ok_or("合成器不支持 zwp_virtual_keyboard_manager_v1")?;
    let seat = state.seat.take().ok_or("合成器没有 wl_seat")?;

    state.im = Some(im_manager.get_input_method(&seat, &qh, ()));
    state.vk = Some(vk_manager.create_virtual_keyboard(&seat, &qh, ()));

    // 第二次往返：等这两个对象在合成器那边建好，之后它才会给我们 activate
    queue.roundtrip(&mut state)?;

    // 托盘图标（SNI）：事件驱动推送，空闲 0 唤醒、切模式 0ms 瞬时刷新；
    // 点击托盘菜单/左键切中英时通过控制 socket 回传给主循环。
    // 起不来不影响打字，只是桌面的 tray 里没有那个「中」/「英」。
    if options.tray
        && let Some(control) = &state.control
    {
        let sock_path = control.path().to_path_buf();
        let initial_status = format!("OK\t{}", state.status_fields());
        state.tray = tray::spawn(&sock_path, &initial_status, debug);
    }

    run_loop(&mut state, &mut queue)
}

/// 建命令 socket。建不上（比如 /tmp 满了、$XDG_RUNTIME_DIR 有问题）不该影响打字，
/// 所以只吼一声，输入法照常跑
fn bind_control() -> Option<Control> {
    let path = control::socket_path();
    match Control::bind(&path) {
        Ok(control) => {
            if std::env::var_os("PLIERS_DEBUG").is_some() {
                eprintln!("pliers: 命令 socket 在 {}", path.display());
            }
            Some(control)
        }
        Err(e) => {
            eprintln!(
                "pliers: 命令 socket {} 建不起来（{e}）：pliers status/mode/toggle/reload/set 这次用不了",
                path.display()
            );
            None
        }
    }
}

/// 主循环。
///
/// 要同时等两个东西：合成器的事件（Wayland socket）和 `pliers ...` 发过来的命令
/// （命令 socket）。所以不能再用 `blocking_dispatch()`（它只等 Wayland），
/// 改成标准的"两源事件循环"：
///
/// 1. 先把攒着的请求 flush 出去，再派发已经收到的事件；
/// 2. 真没活干了，`poll(2)` 两个 fd 一起等（不设超时，睡到有人叫醒为止）；
/// 3. 谁可读处理谁。
///
/// `prepare_read()` 拿到的守卫如果没读就要 drop 掉 —— 那表示"这次不读 socket 了"，
/// 连接会退回可写状态（不然下次发请求会被挡住）
///
/// poll 带超时（`WATCH_INTERVAL`）是为了**自动重读配置文件**：文件被改了不会有人来叫醒我们，
/// 只能隔一会儿自己看一眼 mtime
fn run_loop(
    state: &mut State,
    queue: &mut wayland_client::EventQueue<State>,
) -> Result<(), Box<dyn Error>> {
    let signal_guard = signal::SignalGuard::install();
    while !state.quit {
        if signal_guard
            .as_ref()
            .is_some_and(signal::SignalGuard::triggered)
        {
            state.quit = true;
            break;
        }
        queue.flush()?;
        if queue.dispatch_pending(state)? == 0 {
            let Some(guard) = queue.prepare_read() else {
                continue; // 还有没派发的，回到循环开头
            };
            let wayland = guard.connection_fd().as_raw_fd();
            let mut fds: Vec<std::os::fd::RawFd> = vec![wayland];
            if let Some(control) = state.control.as_ref() {
                fds.push(control.fd());
            }
            if let Some(watcher) = state.theme_watcher.as_ref() {
                fds.push(watcher.fd());
            }
            if let Some(file_watcher) = state.file_watcher.as_ref() {
                fds.push(file_watcher.fd());
            }
            if let Some(sig) = signal_guard.as_ref() {
                fds.push(sig.fd());
            }
            let ready = poll::readable(&fds, state.poll_timeout())?;
            if ready[0] {
                guard.read()?;
                queue.dispatch_pending(state)?;
            } else {
                drop(guard); // 是命令来了、系统主题/文件变了、收到信号或定时到点：取消这次读
            }
        } else if let Some(guard) = queue.prepare_read() {
            // 刚刚派发过一批事件（可能耗时较长），先非阻塞排空已到达 socket 的后续事件（尤其是抬起事件），
            // 再判定 repeat_due()，避免误把已松开的键当成长按重复
            let wayland = guard.connection_fd().as_raw_fd();
            let ready = poll::readable(&[wayland], Some(std::time::Duration::ZERO))?;
            if ready[0] {
                guard.read()?;
                queue.dispatch_pending(state)?;
            } else {
                drop(guard);
            }
        }
        if signal_guard
            .as_ref()
            .is_some_and(signal::SignalGuard::triggered)
        {
            state.quit = true;
            break;
        }
        // 提示到点了就自己收掉，别等下一个按键（切完中英文不打字的话，
        // 等按键就等于一直挂在那儿）
        state.expire_notice();
        state.repeat_due();
        state.serve_control();
        state.sync_system_theme();
        let should_check_files = state
            .file_watcher
            .as_ref()
            .is_none_or(watch::FileWatcher::take_dirty);
        if should_check_files {
            state.reload_if_config_changed();
        }
    }
    Ok(())
}

/// 多久看一眼配置文件有没有被改。人保存文件到生效最多等这么久；
/// 1 秒的 stat 一次，代价可以忽略
const WATCH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(700);

/// 模式提示（「中」/「英」、删词那句）在屏幕上停留多久。
///
/// 以前是"等下一个按键才收"：切完中英文不打字，那个小方块就一直挂在光标那儿。
/// 现在到点自己收 —— 600ms 够看清一个字，又不至于挡着看
const NOTICE_DURATION: std::time::Duration = std::time::Duration::from_millis(600);

/// 监听文件列表的快照（配置文件 + 当前自定义皮肤 + 当前自定义方案及纯文本码表）
fn watch_stamp(config: &Config) -> Vec<(std::path::PathBuf, Option<(std::time::SystemTime, u64)>)> {
    config
        .watched_paths()
        .into_iter()
        .map(|path| {
            let meta = std::fs::metadata(&path)
                .ok()
                .and_then(|m| m.modified().ok().map(|t| (t, m.len())));
            (path, meta)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::dispatch::repeatable;
    use super::*;

    #[test]
    fn 提示到点才算过期() {
        // 没在提示：什么时候都不算到点（不然会把候选框一起收掉）
        let mut state = State {
            notice_until: Some(std::time::Instant::now() - NOTICE_DURATION),
            ..State::default()
        };
        assert!(!state.notice_expired());

        // 在提示、但时间还没到
        state.notice = true;
        state.notice_until = Some(std::time::Instant::now() + NOTICE_DURATION);
        assert!(!state.notice_expired());

        // 到点了
        state.notice_until = Some(std::time::Instant::now() - std::time::Duration::from_millis(1));
        assert!(state.notice_expired());
    }

    #[test]
    fn 提示没到点时_poll_提前醒() {
        // 无 file_watcher 兜底时按 WATCH_INTERVAL 醒
        let state = State::default();
        assert_eq!(state.poll_timeout(), Some(WATCH_INTERVAL));

        // 有提示在倒计时：得在它到点之前醒过来（不然提示要等到下一次按键才消失）
        let left = std::time::Duration::from_millis(80);
        let state = State {
            notice: true,
            notice_until: Some(std::time::Instant::now() + left),
            ..State::default()
        };
        let timeout = state.poll_timeout().expect("有提示时应有超时");
        assert!(timeout <= left, "poll 睡太久了：{timeout:?} > {left:?}");
        assert!(timeout > std::time::Duration::ZERO);
    }

    #[test]
    fn 按住键时_poll_按重复的节拍醒() {
        let mut state = State::default();
        assert_eq!(state.poll_timeout(), Some(WATCH_INTERVAL));

        // 按住退格：poll 得在"该重复下一个"之前醒过来，不然按住不放就是不删
        state.repeat.set_info(25, 10);
        state.repeat.key(
            14,
            pliers_engine::key::xkb::BACKSPACE,
            true,
            true,
            std::time::Instant::now(),
        );
        let timeout = state.poll_timeout().expect("长按重复时应有超时");
        assert!(
            timeout <= std::time::Duration::from_millis(10),
            "按住退格时 poll 睡太久了：{timeout:?}"
        );
    }

    #[test]
    fn 修饰键和切换键不重复() {
        let state = State::default();
        // Shift_L / Control_L / Caps_Lock：真键盘按住也不重复
        for keysym in [0xffe1, 0xffe2, 0xffe3, 0xffe5] {
            assert!(!repeatable(&state, keysym), "0x{keysym:04x} 不该重复");
        }
        // 普通字母键：重复
        assert!(repeatable(&state, 0x61));

        // Ctrl+空格是默认的切换键：按住不放会来回切中英文，所以不重复
        let ctrl = State {
            ctrl_held: true,
            ..State::default()
        };
        assert!(!repeatable(&ctrl, pliers_engine::key::xkb::SPACE));
        // 没按 Ctrl 的空格照旧重复（组词完了按住空格就是一直打空格）
        assert!(repeatable(&state, pliers_engine::key::xkb::SPACE));
    }

    #[test]
    fn 识别密码框与无痕敏感输入框内容类型() {
        assert!(!is_password_purpose(0)); // normal
        assert!(!is_password_purpose(7)); // name
        assert!(is_password_purpose(CONTENT_PURPOSE_PASSWORD)); // 8 = password
        assert!(is_password_purpose(CONTENT_PURPOSE_PIN)); // 9 = pin

        assert!(!is_sensitive_content(0, 0));
        assert!(is_sensitive_content(0x80, 0)); // sensitive_data（无痕窗口）
        assert!(is_sensitive_content(0x40, 0)); // hidden_text
        assert!(is_sensitive_content(0, CONTENT_PURPOSE_PASSWORD));
        assert!(is_sensitive_content(0, CONTENT_PURPOSE_PIN));

        assert!(!is_english_purpose(0)); // normal
        assert!(is_english_purpose(CONTENT_PURPOSE_URL));
        assert!(is_english_purpose(CONTENT_PURPOSE_EMAIL));
        assert!(is_english_purpose(CONTENT_PURPOSE_DIGITS));
        assert!(is_english_purpose(CONTENT_PURPOSE_NUMBER));
        assert!(is_english_purpose(CONTENT_PURPOSE_TERMINAL));
        assert!(!is_english_purpose(CONTENT_PURPOSE_PASSWORD));
    }
}
