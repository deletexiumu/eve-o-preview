// SPDX-License-Identifier: GPL-3.0-or-later
//
// 后台看配置文件有没有被别的程序改过（docs/design-config-location.md 第 4 节）。
// 每秒看一次修改时间与大小：变了且连续两次相同（编辑器写完了）时读出内容，连同读之前的写盘计数交给主线程。
// 主线程每次写盘都让计数加一，收到时计数已变的内容丢弃：那可能是应用自己写新内容之前的旧文件。
// 用轮询而不用系统的目录通知：网络盘与部分同步盘不发通知，而一个小文件每秒看一次几乎没有开销。
// 停止时不等线程结束：网络盘断开时它可能正卡在系统调用里，不能让主线程跟着等。

//! 配置文件的外部改动。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, SystemTime};

/// 看一次的间隔。
const INTERVAL: Duration = Duration::from_secs(1);

/// 后台读到的一份内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// 读之前的写盘计数。
    pub writes: u64,
    /// 文件的内容。
    pub bytes: Vec<u8>,
}

/// 看着一个文件的后台线程。丢掉它就停止。
#[derive(Debug)]
pub struct ConfigWatcher {
    /// 控制通道，丢掉时线程在下一次等待里醒来退出。
    _stop: Sender<()>,
    /// 后台线程送来的内容。
    changes: Receiver<FileChange>,
}

impl ConfigWatcher {
    /// 开始看 path。writes 是主线程的写盘计数。
    /// 文件的现状也会送一次：读配置与开始看之间的改动不会漏，内容没变时由主线程忽略。
    pub fn start(path: PathBuf, writes: Arc<AtomicU64>) -> io::Result<Self> {
        Self::start_every(path, writes, INTERVAL)
    }

    /// 同 `start`，间隔由测试给。
    fn start_every(path: PathBuf, writes: Arc<AtomicU64>, interval: Duration) -> io::Result<Self> {
        let (stop, control) = mpsc::channel::<()>();
        let (sender, changes) = mpsc::channel();
        thread::Builder::new()
            .name("config-watch".into())
            .spawn(move || {
                let mut probe = Probe::default();
                while let Err(RecvTimeoutError::Timeout) = control.recv_timeout(interval) {
                    if let Some(change) = probe.step(&path, &writes)
                        && sender.send(change).is_err()
                    {
                        return;
                    }
                }
            })?;
        Ok(Self { _stop: stop, changes })
    }

    /// 最近一次送来的内容；更早的已经过时，丢掉。
    pub fn latest(&self) -> Option<FileChange> {
        self.changes.try_iter().last()
    }
}

/// 文件的修改时间与大小。
type Signature = (SystemTime, u64);

/// 两次之间记住的东西。
#[derive(Debug, Default)]
struct Probe {
    /// 上一次看到的。
    seen: Option<Signature>,
    /// 已经送出内容的那一次。
    sent: Option<Signature>,
}

impl Probe {
    /// 看一次；文件变了且已经稳定时读出内容。文件不在或读不了时什么也不送，下一次再看。
    fn step(&mut self, path: &Path, writes: &AtomicU64) -> Option<FileChange> {
        let signature = signature(path);
        let stable = self.seen == signature;
        self.seen = signature;
        if signature.is_none() {
            // 文件没了：再出现时即使时间与大小都相同也重新送一次。
            self.sent = None;
            return None;
        }
        if !stable || self.sent == signature {
            return None;
        }
        // 先取计数再读：读的过程中主线程写了盘时，这份内容作废。
        let count = writes.load(Ordering::SeqCst);
        // 读失败（编辑器正占着文件）时不记为已送出，下一次再读。
        let bytes = fs::read(path).ok()?;
        self.sent = signature;
        Some(FileChange { writes: count, bytes })
    }
}

/// 读文件的修改时间与大小；不存在、读不到或不是文件时为 `None`。
fn signature(path: &Path) -> Option<Signature> {
    let metadata = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
    Some((metadata.modified().ok()?, metadata.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_session::tests::TempDir;

    /// 稳定后才送、只送一次；内容变了再送；文件消失又出现时重新送。
    #[test]
    fn sends_once_per_stable_change() {
        let dir = TempDir::new("watch");
        let path = dir.0.join("config.json");
        let writes = AtomicU64::new(7);
        let mut probe = Probe::default();
        assert_eq!(probe.step(&path, &writes), None);
        fs::write(&path, "one").unwrap();
        // 第一次看到变化：可能还没写完，等下一次。
        assert_eq!(probe.step(&path, &writes), None);
        let change = probe.step(&path, &writes).unwrap();
        assert_eq!((change.writes, change.bytes.as_slice()), (7, b"one".as_slice()));
        assert_eq!(probe.step(&path, &writes), None);
        fs::write(&path, "three").unwrap();
        assert_eq!(probe.step(&path, &writes), None);
        assert_eq!(probe.step(&path, &writes).unwrap().bytes, b"three");
        // U 盘拔掉又插上：内容没变也要送，主线程靠它恢复写盘。
        let saved = dir.0.join("away.json");
        fs::rename(&path, &saved).unwrap();
        assert_eq!(probe.step(&path, &writes), None);
        fs::rename(&saved, &path).unwrap();
        assert_eq!(probe.step(&path, &writes), None);
        assert_eq!(probe.step(&path, &writes).unwrap().bytes, b"three");
    }

    /// 线程能送来内容，只取最新的一份。
    #[test]
    fn thread_delivers_content() {
        let dir = TempDir::new("watch-thread");
        let path = dir.0.join("config.json");
        fs::write(&path, "text").unwrap();
        let writes = Arc::new(AtomicU64::new(0));
        let watcher = ConfigWatcher::start_every(path, writes, Duration::from_millis(5)).unwrap();
        // 最多等 5 秒，正常几十毫秒就到。
        let change = (0..1000).find_map(|_| {
            thread::sleep(Duration::from_millis(5));
            watcher.latest()
        });
        assert_eq!(change.unwrap().bytes, b"text");
    }
}
