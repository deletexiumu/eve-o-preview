// SPDX-License-Identifier: GPL-3.0-or-later
//
// 把自带的总览放进 EVE 的总览文件夹（docs/design-overview-pack.md 第 4、5 节），对应 macOS 的 OverviewInstaller。
// - sync：核对每一份总览，需要时写入，返回合起来的结果。规则在 eveo_core::overview，这里只读写文件；
// - OverviewService：在后台线程里跑 sync（「文档」可能在 OneDrive 上，读文件会等下载），一次只跑一个，
//   期间又有新的请求时，跑完再用最新的请求跑一次。
//
// 写入分两种，都先写临时文件：
// - 目标原来不存在：不能覆盖用户刚好同时导出的同名文件。std 的 rename 在 Windows 上会替换目标，
//   所以用「建硬链接、再删临时文件」，目标已存在时系统直接报错。文件系统不支持硬链接时改用只创建的方式直接写。
// - 目标是发布过的旧版：替换前再读一次散列，变了就放弃。

//! 自带总览的核对与写入。

use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use eveo_core::overview::{FolderAccess, OverviewStatus, OverviewWrite, manifest, plan, worst};
use eveo_core::update::checksums::sha256_hex;

use crate::log::Logger;

/// 日志的类别。
const LOG: Logger = Logger::new("Overview");
/// 总览文件夹的名字。
const OVERVIEW: &str = "Overview";
/// 临时文件名的开头与结尾。以 `.` 开头、不是 `.yaml`，不会出现在游戏的导入列表里。
const TEMP_PREFIX: &str = ".eveo-overview-";
/// 见 [`TEMP_PREFIX`]。
const TEMP_SUFFIX: &str = ".tmp";
/// 临时文件放了这么久就是以前留下的。
const STALE_TEMP: Duration = Duration::from_secs(600);
/// 成品，嵌进 exe；第一项与清单里的 file 对应。
const FILES: [(&str, &[u8]); 2] = [
    (
        "deathknowing.yaml",
        include_bytes!("../../../../shared/static/overview/deathknowing.yaml"),
    ),
    (
        "deathknowing-flashing.yaml",
        include_bytes!("../../../../shared/static/overview/deathknowing-flashing.yaml"),
    ),
];

/// 一次核对要的东西。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewRequest {
    /// `EVE` 文件夹。
    pub eve_directory: String,
    /// 是否自动放入。
    pub enabled: bool,
}

/// 一次核对的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewReport {
    /// 几份合起来的状态。
    pub status: OverviewStatus,
    /// 这个状态是哪一份的。
    pub name: String,
}

/// 核对每一份总览，需要时写入。
pub fn sync(request: &OverviewRequest) -> OverviewReport {
    let manifest = manifest();
    if request.enabled {
        remove_stale_temps(&Path::new(&request.eve_directory).join(OVERVIEW));
    }
    let statuses: Vec<OverviewStatus> = manifest
        .packs
        .iter()
        .map(|pack| {
            let Some((_, bytes)) = FILES.iter().find(|(file, _)| *file == pack.file) else {
                return OverviewStatus::Failed;
            };
            let target = Path::new(&request.eve_directory)
                .join(OVERVIEW)
                .join(pack.file_name());
            sync_file(request, &target, bytes, &pack.released).unwrap_or_else(|error| {
                // 只记种类：完整路径里有用户名。
                LOG.error(format_args!("自带总览没有放好：{:?}", error.kind()));
                OverviewStatus::Failed
            })
        })
        .collect();
    let (index, status) = worst(&statuses).unwrap_or((0, OverviewStatus::Failed));
    OverviewReport {
        status,
        name: manifest
            .packs
            .get(index)
            .map(|p| p.name.clone())
            .unwrap_or_default(),
    }
}

/// 核对一份总览，返回写入之后的状态。
fn sync_file(
    request: &OverviewRequest,
    target: &Path,
    bytes: &[u8],
    released: &[String],
) -> io::Result<OverviewStatus> {
    let folder = if Path::new(&request.eve_directory).is_dir() {
        FolderAccess::Found
    } else {
        FolderAccess::Missing
    };
    let hash = if folder == FolderAccess::Found {
        hash_of(target)?
    } else {
        None
    };
    let (status, write) = plan(folder, hash.as_deref(), request.enabled, released);
    match write {
        OverviewWrite::None => return Ok(status),
        OverviewWrite::Create => create(target, bytes)?,
        OverviewWrite::Replace => replace(target, bytes, hash.as_deref())?,
    }
    LOG.info("自带总览已放进总览文件夹");
    Ok(OverviewStatus::Current)
}

/// 文件的 SHA-256；文件不存在时是 `None`。
fn hash_of(path: &Path) -> io::Result<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(sha256_hex(&bytes))),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// 写一个原来不存在的文件；期间别人建了同名文件时报错，不覆盖。
fn create(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let directory = target.parent().ok_or(ErrorKind::InvalidInput)?;
    // 只建 Overview 这一级：EVE 文件夹不在时应当失败，而不是凭空建出来。
    match fs::create_dir(directory) {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    let temp = write_temp(directory, bytes)?;
    let result = match fs::hard_link(&temp, target) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(error),
        // exFAT 与部分网络盘不支持硬链接：直接写目标，仍然只在它不存在时创建。
        Err(_) => create_directly(target, bytes),
        Ok(()) => Ok(()),
    };
    let _ = fs::remove_file(&temp);
    result
}

/// 替换发布过的旧版。`expected` 是判断时的散列。临时文件写好之后、改名之前再读一次：
/// 用户可能刚好导出了同名文件，变了就当作这次没做成，下个时机重新判断。
fn replace(target: &Path, bytes: &[u8], expected: Option<&str>) -> io::Result<()> {
    let directory = target.parent().ok_or(ErrorKind::InvalidInput)?;
    let temp = write_temp(directory, bytes)?;
    let result = hash_of(target).and_then(|hash| {
        if hash.as_deref() == expected {
            fs::rename(&temp, target)
        } else {
            Err(ErrorKind::AlreadyExists.into())
        }
    });
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 在总览文件夹里写一个临时文件并刷到磁盘，返回它的位置；写到一半失败时删掉。
fn write_temp(directory: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let temp = directory.join(format!("{TEMP_PREFIX}{}{TEMP_SUFFIX}", std::process::id()));
    match write_synced(fs::File::create(&temp), bytes) {
        Ok(()) => Ok(temp),
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(error)
        }
    }
}

/// 删掉以前写到一半被结束时留下的临时文件。只删自己的名字、而且放了一阵的，不碰另一个实例正在写的。
fn remove_stale_temps(directory: &Path) {
    for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let ours = name
            .to_str()
            .is_some_and(|name| name.starts_with(TEMP_PREFIX) && name.ends_with(TEMP_SUFFIX));
        let stale = || {
            let modified = entry.metadata().and_then(|data| data.modified()).ok()?;
            Some(modified.elapsed().ok()? > STALE_TEMP)
        };
        if ours && stale().unwrap_or(false) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// 不经临时文件创建目标；写到一半失败时删掉自己刚建的半个文件。
fn create_directly(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let file = fs::File::options().write(true).create_new(true).open(target)?;
    let result = write_synced(Ok(file), bytes);
    if result.is_err() {
        let _ = fs::remove_file(target);
    }
    result
}

/// 写完并刷到磁盘。句柄在返回前关掉，之后才能建链接或删除。
fn write_synced(file: io::Result<fs::File>, bytes: &[u8]) -> io::Result<()> {
    let mut file = file?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// 后台核对。
#[derive(Default)]
pub struct OverviewService {
    /// 正在跑的一次：它的请求与结果通道。
    running: Option<(OverviewRequest, Receiver<OverviewReport>)>,
    /// 跑完之后要用的下一个请求。
    next: Option<OverviewRequest>,
    /// 最近一次的结果。
    report: Option<OverviewReport>,
}

impl OverviewService {
    /// 请求核对一次。正在跑时排在后面，只留最新的一个。
    pub fn request(&mut self, request: OverviewRequest) {
        if self.running.is_some() {
            self.next = Some(request);
            return;
        }
        let (sender, receiver) = channel();
        let input = request.clone();
        let spawned = std::thread::Builder::new()
            .name("eveo-overview".to_owned())
            .spawn(move || {
                let _ = sender.send(sync(&input));
            });
        // 线程建不出来（系统资源耗尽）时什么也不做，下个时机再试。
        if spawned.is_ok() {
            self.running = Some((request, receiver));
        }
    }

    /// 定时器里调用：取走结果，返回是否有新结果；有排着的请求时接着跑。
    pub fn tick(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some((_, receiver)) = &self.running else {
            return false;
        };
        let result = receiver.try_recv();
        if result == Err(TryRecvError::Empty) {
            return false;
        }
        self.running = None;
        // 通道断开说明线程异常结束，按失败显示。
        self.report = Some(result.unwrap_or(OverviewReport {
            status: OverviewStatus::Failed,
            name: String::new(),
        }));
        if let Some(next) = self.next.take() {
            self.request(next);
        }
        true
    }

    /// 最近一次的结果；还没有结果时是 `None`。
    pub fn report(&self) -> Option<&OverviewReport> {
        self.report.as_ref()
    }
}

#[cfg(test)]
#[path = "overview_tests.rs"]
mod tests;
