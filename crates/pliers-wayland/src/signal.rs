//! `SIGINT` / `SIGTERM` 优雅退出捕获（self-pipe 唤醒 `poll(2)`）。
//!
//! 让输入法在收到 Ctrl+C 或 `systemctl stop` 时走正常退出路径：
//! 清理 `pliers.sock`、释放 Wayland seat，并触发调用方的清理/恢复守卫（如 `--replace` 自动拉回线上服务）。

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

static SIGNAL_QUIT: AtomicBool = AtomicBool::new(false);
static SIGNAL_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

extern "C" fn handle_signal(_sig: libc::c_int) {
    SIGNAL_QUIT.store(true, Ordering::SeqCst);
    let fd = SIGNAL_WRITE_FD.load(Ordering::Acquire);
    if fd >= 0 {
        let byte = [1u8; 1];
        // SAFETY: write(2) 是 POSIX async-signal-safe 的；管道已设为 O_NONBLOCK
        unsafe {
            libc::write(fd, byte.as_ptr().cast(), 1);
        }
    }
}

pub struct SignalGuard {
    read_fd: OwnedFd,
    _write_fd: OwnedFd,
    prev_int: libc::sigaction,
    prev_term: libc::sigaction,
}

impl SignalGuard {
    pub fn install() -> Option<Self> {
        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: fds 是长度为 2 的合法数组
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
            return None;
        }
        // SAFETY: pipe2 成功返回有效的新 fd 对
        let read_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        let write_fd = unsafe { OwnedFd::from_raw_fd(fds[1]) };

        SIGNAL_QUIT.store(false, Ordering::SeqCst);
        SIGNAL_WRITE_FD.store(write_fd.as_raw_fd(), Ordering::Release);

        // SAFETY: sigaction 是 POD 结构体
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = handle_signal as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        // SAFETY: 清空信号掩码
        unsafe { libc::sigemptyset(&mut action.sa_mask) };

        let mut prev_int: libc::sigaction = unsafe { std::mem::zeroed() };
        let mut prev_term: libc::sigaction = unsafe { std::mem::zeroed() };
        unsafe {
            libc::sigaction(libc::SIGINT, &action, &mut prev_int);
            libc::sigaction(libc::SIGTERM, &action, &mut prev_term);
        }

        Some(Self {
            read_fd,
            _write_fd: write_fd,
            prev_int,
            prev_term,
        })
    }

    pub fn fd(&self) -> RawFd {
        self.read_fd.as_raw_fd()
    }

    pub fn triggered(&self) -> bool {
        if !SIGNAL_QUIT.load(Ordering::Acquire) {
            return false;
        }
        let mut buf = [0u8; 16];
        loop {
            // SAFETY: 非阻塞读排空唤醒管道
            let n =
                unsafe { libc::read(self.read_fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
        }
        true
    }
}

impl Drop for SignalGuard {
    fn drop(&mut self) {
        // 先恢复旧的信号处理器，再清空写端 fd，避免回调访问已关闭 fd
        unsafe {
            libc::sigaction(libc::SIGINT, &self.prev_int, std::ptr::null_mut());
            libc::sigaction(libc::SIGTERM, &self.prev_term, std::ptr::null_mut());
        }
        SIGNAL_WRITE_FD.store(-1, Ordering::Release);
    }
}
