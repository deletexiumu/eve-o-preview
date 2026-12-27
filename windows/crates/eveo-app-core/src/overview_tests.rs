// SPDX-License-Identifier: GPL-3.0-or-later
//
// 自带总览的核对与写入：在临时目录里真的读写文件。判断规则的用例在 eveo-core 的 shared_overview 测试里。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::*;

/// 一个临时的 EVE 文件夹，用完删掉。
struct Eve(PathBuf);

impl Eve {
    /// 名字带进程号与用途，并行的测试互不干扰。
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("eveo-overview-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("EVE")).unwrap();
        Self(root)
    }

    /// 核对请求。
    fn request(&self, enabled: bool) -> OverviewRequest {
        let eve_directory = self.0.join("EVE").to_str().unwrap().to_owned();
        OverviewRequest {
            eve_directory,
            enabled,
        }
    }

    /// 第几份总览的目标文件。
    fn file(&self, index: usize) -> PathBuf {
        self.0
            .join("EVE")
            .join(OVERVIEW)
            .join(manifest().packs[index].file_name())
    }
}

impl Drop for Eve {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 嵌进来的成品与清单对得上：每一份都有内容，散列是 released 的最后一项。
#[test]
fn embedded_files_match_manifest() {
    let manifest = manifest();
    assert_eq!(manifest.packs.len(), FILES.len());
    for pack in &manifest.packs {
        let (_, bytes) = FILES.iter().find(|(file, _)| *file == pack.file).expect("成品");
        assert_eq!(pack.released.last(), Some(&sha256_hex(bytes)), "{}", pack.name);
    }
}

/// 没有 Overview 文件夹时建它并放入全部总览；再跑一次什么也不变，也不留下临时文件。
#[test]
fn creates_folder_and_files() {
    let eve = Eve::new("create");
    for _ in 0..2 {
        assert_eq!(sync(&eve.request(true)).status, OverviewStatus::Current);
        let count = fs::read_dir(eve.0.join("EVE").join(OVERVIEW)).unwrap().count();
        assert_eq!(count, manifest().packs.len());
    }
    assert_eq!(fs::read(eve.file(0)).unwrap(), FILES[0].1);
}

/// 开关关着时只报告，不建文件夹；没有 EVE 文件夹时也不建。
#[test]
fn writes_nothing_when_off_or_without_eve() {
    let eve = Eve::new("off");
    assert_eq!(sync(&eve.request(false)).status, OverviewStatus::Missing);
    assert!(!eve.0.join("EVE").join(OVERVIEW).exists());
    fs::remove_dir(eve.0.join("EVE")).unwrap();
    assert_eq!(sync(&eve.request(true)).status, OverviewStatus::NoEveFolder);
    assert!(!eve.0.join("EVE").exists());
}

/// 用户自己的同名文件不动，状态里写明是哪一份；另一份照常放入。
#[test]
fn keeps_users_file() {
    let eve = Eve::new("user");
    fs::create_dir(eve.0.join("EVE").join(OVERVIEW)).unwrap();
    fs::write(eve.file(1), "mine").unwrap();
    let report = sync(&eve.request(true));
    assert_eq!(report.status, OverviewStatus::Modified);
    assert_eq!(report.name, manifest().packs[1].name);
    assert_eq!(fs::read(eve.file(1)).unwrap(), b"mine");
    assert_eq!(fs::read(eve.file(0)).unwrap(), FILES[0].1);
}

/// 以前发布过的一版：开关开着时换成当前版，关着时只报告。
#[test]
fn replaces_released_version() {
    let eve = Eve::new("old");
    fs::create_dir(eve.0.join("EVE").join(OVERVIEW)).unwrap();
    let target = eve.file(0);
    fs::write(&target, "old").unwrap();
    let released = [sha256_hex(b"old"), sha256_hex(b"new")];
    let run = |enabled| sync_file(&eve.request(enabled), &target, b"new", &released).unwrap();
    assert_eq!(run(false), OverviewStatus::Outdated);
    assert_eq!(fs::read(&target).unwrap(), b"old");
    assert_eq!(run(true), OverviewStatus::Current);
    assert_eq!(fs::read(&target).unwrap(), b"new");
}

/// 判断之后才出现的同名文件不被覆盖，两条写入路径都一样，也不留下临时文件。
#[test]
fn create_never_overwrites() {
    let eve = Eve::new("race");
    let target = eve.file(0);
    create(&target, b"first").unwrap();
    assert_eq!(
        create(&target, b"second").unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!(
        create_directly(&target, b"second").unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&target).unwrap(), b"first");
    assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
}

/// 判断之后目标变了（用户刚导出了同名文件）：不替换，也不留下临时文件。
#[test]
fn replace_rechecks_target() {
    let eve = Eve::new("recheck");
    let target = eve.file(0);
    create(&target, b"mine").unwrap();
    let old = sha256_hex(b"old");
    assert_eq!(
        replace(&target, b"new", Some(&old)).unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&target).unwrap(), b"mine");
    assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
}

/// 只清掉自己留下的、放了很久的临时文件；刚写的与别的文件不动。
#[test]
fn removes_only_stale_temps() {
    let eve = Eve::new("stale");
    let folder = eve.0.join("EVE").join(OVERVIEW);
    fs::create_dir(&folder).unwrap();
    let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
    for (name, old) in [
        (".eveo-overview-1.tmp", true),
        (".eveo-overview-2.tmp", false),
        ("mine.tmp", true),
    ] {
        let file = fs::File::create(folder.join(name)).unwrap();
        if old {
            file.set_modified(hour_ago).unwrap();
        }
    }
    sync(&eve.request(true));
    assert!(!folder.join(".eveo-overview-1.tmp").exists());
    assert!(folder.join(".eveo-overview-2.tmp").exists());
    assert!(folder.join("mine.tmp").exists());
}

/// 后台核对：正在跑时来的请求排在后面，最后的结果是最新那个请求的。
#[test]
fn service_runs_latest_request() {
    let eve = Eve::new("service");
    let mut service = OverviewService::default();
    service.request(eve.request(false));
    service.request(eve.request(false));
    service.request(eve.request(true));
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut results = 0;
    while results < 2 && Instant::now() < deadline {
        results += usize::from(service.tick());
        std::thread::sleep(Duration::from_millis(5));
    }
    // 中间那个被最新的顶掉，所以一共两次。
    assert_eq!(results, 2);
    assert_eq!(service.report().map(|r| r.status), Some(OverviewStatus::Current));
    assert!(!service.tick());
}
