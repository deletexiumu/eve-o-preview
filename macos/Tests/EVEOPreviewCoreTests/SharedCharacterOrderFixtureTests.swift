// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一致性测试：角色列表的手动顺序，用例在 shared/fixtures/character-order，与 Windows 版共用
// （docs/windows/architecture.md 5.4 节）。Windows 端的对应测试是
// windows/crates/eveo-core/tests/shared_character_order.rs。

import Foundation
import Testing
import EVEOPreviewCore

/// 与 Windows 版共用的角色列表顺序用例。
struct SharedCharacterOrderFixtureTests {
    /// cases.json 的顶层，每组对应一个函数。
    private struct File: Decodable {
        let arranged: [ArrangedCase]
        let moving: [MovingCase]
        let stepping: [SteppingCase]
        let insertionSlot: [SlotCase]
        let destination: [DestinationCase]
    }

    /// 显示的顺序。
    private struct ArrangedCase: Decodable {
        let name: String
        let known: [String]
        let order: [String]
        let expected: [String]
    }

    /// 移到某个角色前面；`before` 为 nil 是最后。
    private struct MovingCase: Decodable {
        let name: String
        let character: String
        let before: String?
        let known: [String]
        let order: [String]
        let expected: [String]
    }

    /// 上移、下移、移到两端。
    private struct SteppingCase: Decodable {
        let name: String
        let character: String
        let offset: Int
        let known: [String]
        let order: [String]
        let expected: [String]
    }

    /// 指针落在哪条缝。
    private struct SlotCase: Decodable {
        let name: String
        let pointerY: Double
        let rowPitch: Double
        let count: Int
        let expected: Int
    }

    /// 松手后放到哪里；`expected` 为 nil 是没有移动。
    private struct DestinationCase: Decodable {
        let name: String
        let slot: Int
        let character: String
        let shown: [String]
        let expected: Expected?

        /// `before` 为 nil 是放到最后。
        struct Expected: Decodable {
            let before: String?
        }
    }

    /// 读用例。本文件在 macos/Tests/EVEOPreviewCoreTests，往上 4 级是仓库根目录。
    private static func load() throws -> File {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let url = root.appendingPathComponent("shared/fixtures/character-order/cases.json")
        return try JSONDecoder().decode(File.self, from: Data(contentsOf: url))
    }

    /// JSON 里的 `before` 换成去处。
    private static func destination(_ before: String?) -> CharacterOrder.Destination {
        before.map { .before($0) } ?? .end
    }

    /// 显示顺序与移动。
    @Test func orderCases() throws {
        let file = try Self.load()
        // 每组都有用例，免得改了键名后静默跳过。
        #expect(!file.arranged.isEmpty && !file.moving.isEmpty && !file.stepping.isEmpty)
        for item in file.arranged {
            #expect(CharacterOrder.arranged(known: item.known, order: item.order) == item.expected, "\(item.name)")
        }
        for item in file.moving {
            let actual = CharacterOrder.moving(item.character, to: Self.destination(item.before),
                                               known: item.known, order: item.order)
            #expect(actual == item.expected, "\(item.name)")
        }
        for item in file.stepping {
            let actual = CharacterOrder.stepping(item.character, by: item.offset, known: item.known,
                                                 order: item.order)
            #expect(actual == item.expected, "\(item.name)")
        }
    }

    /// 拖动的落点。
    @Test func dragCases() throws {
        let file = try Self.load()
        #expect(!file.insertionSlot.isEmpty && !file.destination.isEmpty)
        for item in file.insertionSlot {
            let actual = CharacterOrder.insertionSlot(pointerY: item.pointerY, rowPitch: item.rowPitch,
                                                      count: item.count)
            #expect(actual == item.expected, "\(item.name)")
        }
        for item in file.destination {
            let expected = item.expected.map { Self.destination($0.before) }
            let actual = CharacterOrder.destination(slot: item.slot, dragging: item.character, shown: item.shown)
            #expect(actual == expected, "\(item.name)")
        }
    }
}
