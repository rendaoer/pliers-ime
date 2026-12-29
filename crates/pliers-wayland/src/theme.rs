//! 系统浅色/深色主题检测与实时监听。
//!
//! 通过 XDG Desktop Portal 的 `org.freedesktop.portal.Settings` 接口读取并订阅
//! `org.freedesktop.appearance` / `color-scheme`：
//!
//! * `0` = 无偏好 → 默认浅色（`Light`）
//! * `1` = 偏好深色 → 深色（`Dark`）
//! * `2` = 偏好浅色 → 浅色（`Light`）
//!
//! 当桌面环境切换浅色/深色主题（如 Noctalia / GNOME / KDE / xdg-desktop-portal-gtk）时，
//! 后台监听线程收到 `SettingChanged` 信号后会更新原子状态并往唤醒管写一个字节，
//! 主循环 `poll(2)` 立刻醒来切换候选框皮肤与托盘图标，无需重启或轮询。

use std::future::poll_fn;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use pliers_engine::skin::SystemColorScheme;
use zbus::export::futures_core::Stream;
use zbus::{Connection, OwnedVariant, Proxy, Variant, block_on};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_SETTINGS_IFACE: &str = "org.freedesktop.portal.Settings";
const APPEARANCE_NS: &str = "org.freedesktop.appearance";
const COLOR_SCHEME_KEY: &str = "color-scheme";

const SCHEME_LIGHT: u8 = 0;
const SCHEME_DARK: u8 = 1;

fn encode(scheme: SystemColorScheme) -> u8 {
    match scheme {
        SystemColorScheme::Light => SCHEME_LIGHT,
        SystemColorScheme::Dark => SCHEME_DARK,
    }
}

fn decode(raw: u8) -> SystemColorScheme {
    match raw {
        SCHEME_DARK => SystemColorScheme::Dark,
        _ => SystemColorScheme::Light,
    }
}

/// 从可能多层嵌套的 DBus Variant（如 `v(v(u32))`）中取出 `u32`
fn extract_u32(mut value: &Variant<'_>) -> Option<u32> {
    loop {
        match value {
            Variant::U32(n) => return Some(*n),
            Variant::Variant(inner) => value = inner,
            _ => return None,
        }
    }
}

/// 读取当前系统的浅色/深色偏好；查询失败（无 DBus / 无 Portal）时返回默认 `Light`。
pub fn detect() -> SystemColorScheme {
    block_on(async {
        let Ok(conn) = Connection::session().await else {
            return SystemColorScheme::Light;
        };
        read_scheme(&conn).await.unwrap_or(SystemColorScheme::Light)
    })
}

async fn read_scheme(conn: &Connection) -> Option<SystemColorScheme> {
    let reply = conn
        .call_method(
            Some(PORTAL_DEST),
            PORTAL_PATH,
            Some(PORTAL_SETTINGS_IFACE),
            "Read",
            &(APPEARANCE_NS, COLOR_SCHEME_KEY),
        )
        .await
        .ok()?;
    let value: OwnedVariant = reply.body().deserialize().ok()?;
    let raw = extract_u32(&Variant::from(value))?;
    Some(SystemColorScheme::from_portal_value(raw))
}

/// 系统主题实时监听器：挂进主循环的 `poll(2)`，系统切换浅/深色时零延迟唤醒。
pub struct Watcher {
    state: Arc<AtomicU8>,
    wakeup_read: UnixStream,
}

impl Watcher {
    /// 启动监听：先同步查一次当前系统主题，再开后台线程订阅 `SettingChanged` 信号。
    ///
    /// 连不上 session DBus（比如无桌面的 mock 测试环境）时返回 `None`，不影响输入法运行。
    pub fn start(debug: bool) -> Option<Self> {
        let (conn, initial) = block_on(async {
            let conn = match Connection::session().await {
                Ok(conn) => conn,
                Err(e) => {
                    if debug {
                        eprintln!("pliers: 连不上 session DBus，跳过系统主题监听（{e}）");
                    }
                    return None;
                }
            };
            let initial = read_scheme(&conn).await.unwrap_or(SystemColorScheme::Light);
            Some((conn, initial))
        })?;
        if debug {
            eprintln!("pliers: 检测到系统主题 = {}", initial.as_str());
        }

        let (read_end, mut write_end) = UnixStream::pair().ok()?;
        read_end.set_nonblocking(true).ok()?;
        write_end.set_nonblocking(true).ok()?;

        let state = Arc::new(AtomicU8::new(encode(initial)));
        let shared = Arc::clone(&state);

        let spawned = std::thread::Builder::new()
            .name("pliers-theme".into())
            .spawn(move || {
                block_on(async move {
                    let proxy = match Proxy::new(
                        &conn,
                        PORTAL_DEST,
                        PORTAL_PATH,
                        PORTAL_SETTINGS_IFACE,
                    )
                    .await
                    {
                        Ok(proxy) => proxy,
                        Err(e) => {
                            if debug {
                                eprintln!("pliers: 建立 Portal Settings 代理失败（{e}）");
                            }
                            return;
                        }
                    };
                    let mut signals = match proxy.receive_signal("SettingChanged").await {
                        Ok(signals) => signals,
                        Err(e) => {
                            if debug {
                                eprintln!("pliers: 订阅系统主题变更信号失败（{e}）");
                            }
                            return;
                        }
                    };

                    while let Some(msg) =
                        poll_fn(|cx| Pin::new(&mut signals).poll_next(cx)).await
                    {
                        let Ok((ns, key, value)): Result<(String, String, OwnedVariant), _> =
                            msg.body().deserialize()
                        else {
                            continue;
                        };
                        if ns != APPEARANCE_NS || key != COLOR_SCHEME_KEY {
                            continue;
                        }
                        let Some(raw) = extract_u32(&Variant::from(value)) else {
                            continue;
                        };
                        let next = SystemColorScheme::from_portal_value(raw);
                        let encoded = encode(next);
                        if shared.swap(encoded, Ordering::SeqCst) != encoded {
                            if debug {
                                eprintln!("pliers: 系统主题切换 → {}", next.as_str());
                            }
                            // 通知主循环立刻醒来刷新皮肤（对端关闭表示进程退出）
                            match write_end.write(&[encoded]) {
                                Ok(_) => {}
                                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                                Err(_) => return,
                            }
                        }
                    }
                });
            });

        if let Err(e) = spawned {
            if debug {
                eprintln!("pliers: 起不了系统主题监听线程（{e}）");
            }
            return None;
        }

        Some(Self {
            state,
            wakeup_read: read_end,
        })
    }

    /// 当前检测到的系统配色偏好
    pub fn current(&self) -> SystemColorScheme {
        decode(self.state.load(Ordering::SeqCst))
    }

    /// 供主循环 `poll(2)` 监听的唤醒 fd
    pub fn fd(&self) -> RawFd {
        self.wakeup_read.as_raw_fd()
    }

    /// 排空唤醒管里的字节（避免反复触发可读）
    pub fn drain(&self) {
        let mut buf = [0u8; 32];
        let mut reader = &self.wakeup_read;
        while matches!(reader.read(&mut buf), Ok(n) if n > 0) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解析多层嵌套的_portal_color_scheme() {
        let direct = Variant::U32(1);
        assert_eq!(extract_u32(&direct), Some(1));

        let nested = Variant::Variant(Box::new(Variant::U32(2)));
        assert_eq!(extract_u32(&nested), Some(2));

        let double_nested = Variant::Variant(Box::new(Variant::Variant(Box::new(Variant::U32(1)))));
        assert_eq!(extract_u32(&double_nested), Some(1));

        let wrong = Variant::from("dark");
        assert_eq!(extract_u32(&wrong), None);
    }

    #[test]
    fn portal_枚举映射符合默认浅色规则() {
        assert_eq!(
            SystemColorScheme::from_portal_value(0),
            SystemColorScheme::Light
        );
        assert_eq!(
            SystemColorScheme::from_portal_value(1),
            SystemColorScheme::Dark
        );
        assert_eq!(
            SystemColorScheme::from_portal_value(2),
            SystemColorScheme::Light
        );
        assert_eq!(
            SystemColorScheme::from_portal_value(99),
            SystemColorScheme::Light
        );
    }
}
