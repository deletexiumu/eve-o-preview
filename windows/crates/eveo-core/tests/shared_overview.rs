// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一致性测试：自带总览的规则，用例在 shared/fixtures/overview，与 macOS 共用。
// macOS 端的对应测试是 macos/Tests/EVEOPreviewCoreTests/SharedOverviewFixtureTests.swift。
// 文件夹位置的用例两端各一份（路径的写法不同），这里跑 windows 那份。

//! 与 macOS 共用的自带总览用例。

use std::path::PathBuf;

use eveo_core::overview::{
    FolderAccess, OverviewStatus, OverviewWrite, manifest, overview_directory, plan, worst,
};
use serde::Deserialize;

/// cases.json 的顶层。
#[derive(Deserialize)]
struct File {
    /// 总览文件夹的位置。
    folders: Folders,
    /// 判断。
    plans: Vec<PlanCase>,
    /// 几份总览合起来的状态。
    worst: Vec<WorstCase>,
}

/// 两端各一份的位置用例；macOS 那份不读。
#[derive(Deserialize)]
struct Folders {
    windows: Vec<FolderCase>,
}

/// 一个位置用例。
#[derive(Deserialize)]
struct FolderCase {
    name: String,
    configured: Option<String>,
    documents: String,
    expected: String,
}

/// 一个判断用例。
#[derive(Deserialize)]
struct PlanCase {
    name: String,
    folder: FolderAccess,
    file: Option<String>,
    enabled: bool,
    released: Vec<String>,
    status: OverviewStatus,
    write: OverviewWrite,
}

/// 一个合并用例。
#[derive(Deserialize)]
struct WorstCase {
    name: String,
    statuses: Vec<OverviewStatus>,
    index: usize,
}

/// 读共用用例。crate 在 windows/crates/eveo-core，往上三级是仓库根目录。
fn load() -> File {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let text = std::fs::read_to_string(root.join("shared/fixtures/overview/cases.json")).expect("用例");
    serde_json::from_str(&text).expect("用例格式")
}

/// 总览文件夹的位置。
#[test]
fn folders() {
    for case in load().folders.windows {
        let found = overview_directory(case.configured.as_deref(), &case.documents);
        assert_eq!(found, case.expected, "{}", case.name);
    }
}

/// 状态与要做的写入。
#[test]
fn plans() {
    for case in load().plans {
        let found = plan(case.folder, case.file.as_deref(), case.enabled, &case.released);
        assert_eq!(found, (case.status, case.write), "{}", case.name);
    }
}

/// 几份总览合起来显示最需要留意的一份。
#[test]
fn worst_of_several() {
    for case in load().worst {
        let found = worst(&case.statuses).map(|(index, _)| index);
        assert_eq!(found, Some(case.index), "{}", case.name);
    }
    // 没有总览时没有状态。
    assert_eq!(worst(&[]), None);
}

/// 仓库里的清单读得出来，每一份都有名字和至少一个散列。
#[test]
fn manifest_decodes() {
    let manifest = manifest();
    assert!(!manifest.version.is_empty() && !manifest.tabs.is_empty());
    assert!(!manifest.packs.is_empty());
    assert!(
        manifest
            .packs
            .iter()
            .all(|p| !p.name.is_empty() && !p.released.is_empty())
    );
}
