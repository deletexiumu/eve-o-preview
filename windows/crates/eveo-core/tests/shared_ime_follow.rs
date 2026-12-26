// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一致性测试：输入法候选框跟随的规则，用例在 shared/fixtures/ime-follow，与 macOS 共用（架构文档 5.4 节）。
// macOS 端的对应测试是 macos/Tests/EVEOPreviewCoreTests/SharedImeFollowFixtureTests.swift。
// 这里只跑锚点部分：摆放与范围的用例只有 macOS 用（Windows 由输入法自己摆放）。键盘布局的判断只有 Windows 用，在末尾单独测。

//! 与 macOS 共用的候选框跟随用例。

use std::path::PathBuf;

use eveo_core::geometry::{ScreenPoint, ScreenRect};
use eveo_core::ime_follow::{ImeAnchorBook, uses_ime};
use eveo_core::model::WindowId;
use serde::Deserialize;

/// cases.json 的顶层；其余部分只有 macOS 用，不读。
#[derive(Deserialize)]
struct File {
    /// 单击的判定与锚点的取用。
    anchors: Vec<AnchorCase>,
}

/// 一组依次执行的步骤。
#[derive(Deserialize)]
struct AnchorCase {
    /// 用例说明。
    name: String,
    /// 步骤。
    steps: Vec<Step>,
}

/// 对锚点簿的一个操作。
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Step {
    /// 左键按下。
    Press { point: ScreenPoint },
    /// 在客户端上松开。
    Release {
        point: ScreenPoint,
        window: u64,
        rect: ScreenRect,
        scale: f64,
        expected: bool,
    },
    /// 松开时不在客户端上。
    Cancel,
    /// 只留下在线的客户端。
    Retain { windows: Vec<u64> },
    /// 取锚点。
    Resolve {
        window: u64,
        rect: ScreenRect,
        expected: Option<ScreenPoint>,
    },
}

/// 读用例文件。
fn load() -> File {
    // crate 在 windows/crates/eveo-core，往上三级是仓库根目录。
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../shared/fixtures/ime-follow/cases.json");
    let text = std::fs::read_to_string(&path).expect("读用例");
    serde_json::from_str(&text).expect("用例格式")
}

/// 两个点是否相同，容许浮点误差。
fn near(a: ScreenPoint, b: ScreenPoint) -> bool {
    (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6
}

/// 单击的判定与锚点的取用。
#[test]
fn anchor_cases() {
    let cases = load().anchors;
    assert!(!cases.is_empty());
    for case in cases {
        let mut book = ImeAnchorBook::default();
        for (index, step) in case.steps.into_iter().enumerate() {
            // 失败时指出是第几步。
            let label = format!("{}（第 {} 步）", case.name, index + 1);
            match step {
                Step::Press { point } => book.press(point),
                Step::Release {
                    point,
                    window,
                    rect,
                    scale,
                    expected,
                } => {
                    let recorded = book.release(point, WindowId(window), rect, scale);
                    assert_eq!(recorded, expected, "{label}");
                }
                Step::Cancel => book.cancel(),
                Step::Retain { windows } => book.retain(|id| windows.contains(&id.0)),
                Step::Resolve {
                    window,
                    rect,
                    expected,
                } => match (book.resolve(WindowId(window), rect), expected) {
                    (Some(actual), Some(expected)) => {
                        assert!(near(actual, expected), "{label}：{actual:?} ≠ {expected:?}");
                    }
                    (actual, expected) => assert_eq!(actual, expected, "{label}"),
                },
            }
        }
    }
}

/// 只有中、日、韩的键盘布局要处理，地区不影响。
#[test]
fn ime_languages() {
    // 简体、繁体（台湾、香港）、日文、韩文。
    for lang in [0x0804, 0x0404, 0x0C04, 0x0411, 0x0412] {
        assert!(uses_ime(lang), "{lang:#06x}");
    }
    // 美国英语、俄语、德语。
    for lang in [0x0409, 0x0419, 0x0407, 0] {
        assert!(!uses_ime(lang), "{lang:#06x}");
    }
}
