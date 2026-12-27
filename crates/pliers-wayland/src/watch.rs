//! 基于 `notify`（Linux `inotify`）的事件驱动文件监控。
//!
//! 监听配置文件、词包目录、短语文件、自定义皮肤和自定义方案所在目录；
//! 收到变更事件后通过非阻塞 `pipe(2)` 唤醒主循环的 `poll(2)`，实现零空闲唤醒 + 零延迟热重载。

use std::collections::HashSet;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

pub struct FileWatcher {
    watcher: RecommendedWatcher,
    watched_dirs: HashSet<PathBuf>,
    read_fd: OwnedFd,
    dirty: Arc<AtomicBool>,
    debug: bool,
}

impl FileWatcher {
    /// 启动 `notify` 监听器并注册初始路径的父目录（或目录本身）。
    pub fn start(paths: &[PathBuf], debug: bool) -> Option<Self> {
        let (read_fd, write_fd) = create_wake_pipe()?;
        let dirty = Arc::new(AtomicBool::new(false));
        let dirty_cb = Arc::clone(&dirty);

        // write_fd 移交到 notify 回调线程，FileWatcher 释放导致 watcher 释放后自动关闭
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else {
                return;
            };
            // 只关心可能改变文件内容的事件（忽略纯 Access/Open）
            if matches!(
                event.kind,
                EventKind::Create(_)
                    | EventKind::Modify(_)
                    | EventKind::Remove(_)
                    | EventKind::Any
            ) {
                dirty_cb.store(true, Ordering::Release);
                let byte = [1u8; 1];
                // SAFETY: write_fd 是有效的非阻塞管道写端，忽略 EAGAIN（已有唤醒字节在管道中）
                unsafe {
                    libc::write(write_fd.as_raw_fd(), byte.as_ptr().cast(), 1);
                }
            }
        })
        .ok()?;

        let mut this = Self {
            watcher,
            watched_dirs: HashSet::new(),
            read_fd,
            dirty,
            debug,
        };
        this.sync_paths(paths);
        Some(this)
    }

    /// 根据最新 `watched_paths()` 动态增补需要监听的目录
    pub fn sync_paths(&mut self, paths: &[PathBuf]) {
        for path in paths {
            let dir = watch_target_dir(path);
            if !dir.is_dir() || self.watched_dirs.contains(&dir) {
                continue;
            }
            match self.watcher.watch(&dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    if self.debug {
                        eprintln!("pliers: inotify 已监听目录 {}", dir.display());
                    }
                    self.watched_dirs.insert(dir);
                }
                Err(e) if self.debug => {
                    eprintln!("pliers: 监听目录 {} 失败：{e}", dir.display());
                }
                Err(_) => {}
            }
        }
    }

    /// 交给主循环 `poll(2)` 的可读 fd
    pub fn fd(&self) -> RawFd {
        self.read_fd.as_raw_fd()
    }

    /// 排空唤醒管道并返回是否有待处理的文件变更事件
    pub fn take_dirty(&self) -> bool {
        let mut buf = [0u8; 64];
        loop {
            // SAFETY: read_fd 为非阻塞管道读端
            let n = unsafe { libc::read(self.read_fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
        }
        self.dirty.swap(false, Ordering::AcqRel)
    }
}

/// 若路径本身是已存在目录则监听该目录，否则监听其父目录（捕获原子 rename 写回）
fn watch_target_dir(path: &Path) -> PathBuf {
    if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

fn create_wake_pipe() -> Option<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: fds 是长度为 2 的合法数组
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
        return None;
    }
    // SAFETY: pipe2 成功返回一对有效且尚未归属他人的 fd
    unsafe { Some((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn 文件变更立即触发_inotify_唤醒管道() {
        let dir = std::env::temp_dir().join(format!("pliers-notify-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        std::fs::write(&file, "initial").unwrap();

        let watcher = FileWatcher::start(std::slice::from_ref(&file), false)
            .expect("Linux 下应能创建 inotify 监听器");
        assert!(!watcher.take_dirty());

        // 模拟编辑器原子写回
        let tmp = dir.join("config.toml.tmp");
        std::fs::write(&tmp, "updated").unwrap();
        std::fs::rename(&tmp, &file).unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut woke = false;
        while Instant::now() < deadline {
            if let Ok(ready) = crate::poll::readable(&[watcher.fd()], Some(Duration::from_millis(100)))
                && ready[0]
                && watcher.take_dirty()
            {
                woke = true;
                break;
            }
        }
        assert!(woke, "原子替换文件后应立即通过 notify 唤醒 poll fd");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
