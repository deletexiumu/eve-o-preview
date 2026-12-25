// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一致性测试：角色列表的手动顺序，用例在 shared/fixtures/character-order，与 macOS 共用（架构文档 5.4 节）。
// macOS 端的对应测试是 macos/Tests/EVEOPreviewCoreTests/SharedCharacterOrderFixtureTests.swift。

//! 与 macOS 共用的角色列表顺序用例。

use std::path::PathBuf;

use eveo_core::model::CharacterDestination;
use eveo_core::model::character_order::{arranged, destination, insertion_slot, moving, stepping};
use serde::Deserialize;

/// cases.json 的顶层，每组对应一个函数。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    /// 显示的顺序。
    arranged: Vec<ArrangedCase>,
    /// 移到某个角色前面或最后。
    moving: Vec<MovingCase>,
    /// 上移、下移、移到两端。
    stepping: Vec<SteppingCase>,
    /// 指针落在哪条缝。
    insertion_slot: Vec<SlotCase>,
    /// 松手后放到哪里。
    destination: Vec<DestinationCase>,
}

/// 一个显示顺序的用例。
#[derive(Deserialize)]
struct ArrangedCase {
    /// 用例说明。
    name: String,
    /// 已知角色，按名称排好。
    known: Vec<String>,
    /// 配置里的顺序。
    order: Vec<String>,
    /// 期望的显示顺序。
    expected: Vec<String>,
}

/// 一个移动的用例。
#[derive(Deserialize)]
struct MovingCase {
    /// 用例说明。
    name: String,
    /// 被移动的角色。
    character: String,
    /// 放到谁前面；`None` 是最后。
    before: Option<String>,
    /// 已知角色，按名称排好。
    known: Vec<String>,
    /// 配置里的顺序。
    order: Vec<String>,
    /// 期望的新顺序。
    expected: Vec<String>,
}

/// 一个按位移动的用例。
#[derive(Deserialize)]
struct SteppingCase {
    /// 用例说明。
    name: String,
    /// 被移动的角色。
    character: String,
    /// 移动几位，负数向上。
    offset: i32,
    /// 已知角色，按名称排好。
    known: Vec<String>,
    /// 配置里的顺序。
    order: Vec<String>,
    /// 期望的新顺序。
    expected: Vec<String>,
}

/// 一个落点的用例。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SlotCase {
    /// 用例说明。
    name: String,
    /// 指针到列表顶端的距离。
    pointer_y: f64,
    /// 相邻两行的间距。
    row_pitch: f64,
    /// 行数。
    count: usize,
    /// 期望的缝。
    expected: usize,
}

/// 一个松手的用例。
#[derive(Deserialize)]
struct DestinationCase {
    /// 用例说明。
    name: String,
    /// 松手时的缝。
    slot: usize,
    /// 被拖的角色。
    character: String,
    /// 拖动时显示的列表。
    shown: Vec<String>,
    /// 期望放到哪里；`None` 是没有移动。
    expected: Option<ExpectedDestination>,
}

/// 期望的去处。
#[derive(Deserialize)]
struct ExpectedDestination {
    /// 放到谁前面；`None` 是最后。
    before: Option<String>,
}

/// JSON 里的 `before` 换成去处。
fn to_destination(before: Option<String>) -> CharacterDestination {
    before.map_or(CharacterDestination::End, CharacterDestination::Before)
}

/// 全部用例。
#[test]
fn character_order_cases() {
    // crate 在 windows/crates/eveo-core，往上三级是仓库根目录。
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../shared/fixtures/character-order/cases.json");
    let text = std::fs::read_to_string(&path).expect("读用例");
    let file: File = serde_json::from_str(&text).expect("用例格式");
    // 每组都有用例，免得改了键名后静默跳过。
    assert!(!file.arranged.is_empty() && !file.moving.is_empty() && !file.stepping.is_empty());
    assert!(!file.insertion_slot.is_empty() && !file.destination.is_empty());

    for c in file.arranged {
        assert_eq!(arranged(&c.known, &c.order), c.expected, "{}", c.name);
    }
    for c in file.moving {
        let to = to_destination(c.before);
        assert_eq!(
            moving(&c.character, &to, &c.known, &c.order),
            c.expected,
            "{}",
            c.name
        );
    }
    for c in file.stepping {
        let actual = stepping(&c.character, c.offset, &c.known, &c.order);
        assert_eq!(actual, c.expected, "{}", c.name);
    }
    for c in file.insertion_slot {
        let actual = insertion_slot(c.pointer_y, c.row_pitch, c.count);
        assert_eq!(actual, c.expected, "{}", c.name);
    }
    for c in file.destination {
        let expected = c.expected.map(|e| to_destination(e.before));
        assert_eq!(
            destination(c.slot, &c.character, &c.shown),
            expected,
            "{}",
            c.name
        );
    }
}
