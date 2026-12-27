// SPDX-License-Identifier: GPL-3.0-or-later
//
// 自带总览的规则（docs/design-overview-pack.md 第 4 节），对应 macOS 的 OverviewPack.swift。只做纯计算：
// - Manifest：总览的名字、版本与发布过的每一版的散列；
// - eve_directory、overview_directory：总览文件夹的位置；
// - plan：该不该写、怎么写；
// - worst：几份总览合起来显示哪一个状态。
// 读写文件在 eveo-app-core 的 overview 模块。用例在 shared/fixtures/overview，两端共用。

//! 自带总览的规则。

use std::sync::OnceLock;

use serde::Deserialize;

use crate::combat_log::directory;

/// EVE 在「文档」里的文件夹。
const EVE: &str = "EVE";
/// 日志所在的子文件夹。
const LOGS: &str = "logs";
/// 总览所在的子文件夹。
const OVERVIEW: &str = "Overview";

/// 自带总览的清单（shared/static/overview/manifest.json）。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    /// 版本，写成日期。
    pub version: String,
    /// 标签名，从左到右。
    pub tabs: Vec<String>,
    /// 每一份总览。
    pub packs: Vec<Pack>,
}

/// 清单的全文，嵌进程序。
const MANIFEST: &str = include_str!("../../../../shared/static/overview/manifest.json");

/// 自带总览的清单。嵌进来的文件由单元测试核对，读不出来时（不应发生）按一份都没有处理。
pub fn manifest() -> &'static Manifest {
    static PARSED: OnceLock<Manifest> = OnceLock::new();
    PARSED.get_or_init(|| {
        serde_json::from_str(MANIFEST).unwrap_or(Manifest {
            version: String::new(),
            tabs: Vec::new(),
            packs: Vec::new(),
        })
    })
}

/// 一份总览。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pack {
    /// 名字，也是写进总览文件夹的文件名（不含扩展名）。
    pub name: String,
    /// 成品在仓库里的文件名。
    pub file: String,
    /// 发布过的每一版的 SHA-256，最后一项是当前版。
    pub released: Vec<String>,
}

impl Pack {
    /// 写进总览文件夹的文件名。
    pub fn file_name(&self) -> String {
        format!("{}.yaml", self.name)
    }
}

/// `EVE` 文件夹的情况。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderAccess {
    /// 在，也能读。
    Found,
    /// 不在。
    Missing,
    /// 没有权限（macOS 的「文稿」权限）。
    Denied,
}

/// 一份总览的状态。按从好到坏排列，[`worst`] 靠这个顺序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub enum OverviewStatus {
    /// 总览文件夹里就是当前版。
    #[serde(rename = "current")]
    Current,
    /// 没有文件。
    #[serde(rename = "missing")]
    Missing,
    /// 是以前发布过的一版。
    #[serde(rename = "outdated")]
    Outdated,
    /// 同名文件是用户自己的。
    #[serde(rename = "modified")]
    Modified,
    /// 读写失败。
    #[serde(rename = "failed")]
    Failed,
    /// 没有权限。
    #[serde(rename = "noAccess")]
    NoAccess,
    /// 没有 `EVE` 文件夹。
    #[serde(rename = "noEVEFolder")]
    NoEveFolder,
}

/// 要做的写入。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OverviewWrite {
    /// 不写。
    None,
    /// 只在文件不存在时创建。
    Create,
    /// 替换以前发布过的一版。
    Replace,
}

/// 判断一份总览的状态与要做的写入（4.2 节）。`file` 是目标文件的 SHA-256，没有文件时为 `None`。
pub fn plan(
    folder: FolderAccess,
    file: Option<&str>,
    enabled: bool,
    released: &[String],
) -> (OverviewStatus, OverviewWrite) {
    // 开关关着时只报告状态，不写。
    let when_enabled = |write| if enabled { write } else { OverviewWrite::None };
    match (folder, file) {
        (FolderAccess::Missing, _) => (OverviewStatus::NoEveFolder, OverviewWrite::None),
        (FolderAccess::Denied, _) => (OverviewStatus::NoAccess, OverviewWrite::None),
        (FolderAccess::Found, None) => (OverviewStatus::Missing, when_enabled(OverviewWrite::Create)),
        (FolderAccess::Found, Some(hash)) => {
            if released.last().is_some_and(|current| current == hash) {
                (OverviewStatus::Current, OverviewWrite::None)
            } else if released.iter().any(|old| old == hash) {
                (OverviewStatus::Outdated, when_enabled(OverviewWrite::Replace))
            } else {
                // 不是我们发布过的任何一版：用户自己的文件，不碰。
                (OverviewStatus::Modified, OverviewWrite::None)
            }
        }
    }
}

/// 几份总览里最需要用户留意的一份：返回它的下标与状态；一样坏时取前面的。没有总览时返回 `None`。
pub fn worst(statuses: &[OverviewStatus]) -> Option<(usize, OverviewStatus)> {
    let status = *statuses.iter().max()?;
    let index = statuses.iter().position(|&s| s == status)?;
    Some((index, status))
}

/// `EVE` 文件夹的位置（4.1 节）。`configured` 是配置里的日志目录，`documents` 是「文档」文件夹。
///
/// 只有日志目录的最后两段是 `EVE\logs` 时才用它的上一级：日志的备份可能放在别处，游戏不会去那里找总览。
pub fn eve_directory(configured: Option<&str>, documents: &str) -> String {
    let automatic = directory::join(documents, EVE);
    let root = directory::log_root(configured, &directory::join(&automatic, LOGS));
    match directory::split_last(&root) {
        Some((parent, last)) if last.eq_ignore_ascii_case(LOGS) => {
            let is_eve =
                directory::split_last(parent).is_some_and(|(_, name)| name.eq_ignore_ascii_case(EVE));
            if is_eve { parent.to_owned() } else { automatic }
        }
        _ => automatic,
    }
}

/// 总览文件夹的位置。
pub fn overview_directory(configured: Option<&str>, documents: &str) -> String {
    directory::join(&eve_directory(configured, documents), OVERVIEW)
}
