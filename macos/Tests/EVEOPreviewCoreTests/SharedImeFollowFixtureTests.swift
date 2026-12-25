// SPDX-License-Identifier: GPL-3.0-or-later
//
// 输入法候选框跟随的一致性测试：读 shared/fixtures/ime-follow/cases.json，逐组断言。
// Windows 端的对应测试是 windows/crates/eveo-core/tests/shared_ime_follow.rs，格式说明见该目录的 README.md。

import Foundation
import Testing
import EVEOPreviewCore

/// 与 Windows 版共用的单击判定、锚点取用、摆放与范围用例。
struct SharedImeFollowFixtureTests {
    /// cases.json 的顶层。
    private struct File: Decodable {
        /// 单击的判定与锚点的取用。
        var anchors: [AnchorCase]
        /// 候选框的左上角。
        var placement: [PlacementCase]
        /// 允许摆放的范围。
        var area: [AreaCase]
    }

    /// 一组依次执行的步骤。
    private struct AnchorCase: Decodable {
        var name: String
        var steps: [Step]
    }

    /// 对锚点簿的一个操作。各操作用到的字段不同，缺少必需的字段时 `#require` 报错。
    private struct Step: Decodable {
        var op: String
        var point: ScreenPoint?
        var window: UInt32?
        var windows: [UInt32]?
        var rect: ScreenRect?
        var scale: Double?
        var expected: Expected?
    }

    /// 步骤的期望：`release` 是布尔，`resolve` 是点（没有锚点时是 null，解码成 nil）。
    private enum Expected: Decodable {
        case recorded(Bool)
        case point(ScreenPoint)

        init(from decoder: any Decoder) throws {
            let container = try decoder.singleValueContainer()
            if let value = try? container.decode(Bool.self) {
                self = .recorded(value)
            } else {
                self = .point(try container.decode(ScreenPoint.self))
            }
        }
    }

    /// 一个摆放的用例。
    private struct PlacementCase: Decodable {
        var name: String
        var anchor: ScreenPoint
        var size: ScreenSize
        var area: ScreenRect
        var scale: Double
        var expected: ScreenPoint
    }

    /// 一个范围的用例。
    private struct AreaCase: Decodable {
        var name: String
        var anchor: ScreenPoint
        var window: ScreenRect
        var screens: [Screen]
        var expected: ScreenRect?
    }

    /// 一块显示器。
    private struct Screen: Decodable {
        var frame: ScreenRect
        var visibleFrame: ScreenRect
        var isMain: Bool
        var scale: Double
    }

    /// 读用例文件。本文件在 macos/Tests/EVEOPreviewCoreTests，往上 4 级是仓库根目录。
    private static func load() throws -> File {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let url = root.appendingPathComponent("shared/fixtures/ime-follow/cases.json")
        let data = try #require(try? Data(contentsOf: url), "找不到 \(url.path)")
        return try JSONDecoder().decode(File.self, from: data)
    }

    /// 两个点是否相同，容许浮点误差；都为 nil 也算相同。
    private static func near(_ a: ScreenPoint?, _ b: ScreenPoint?) -> Bool {
        guard let a, let b else { return a == nil && b == nil }
        return abs(a.x - b.x) < 1e-6 && abs(a.y - b.y) < 1e-6
    }

    /// 单击的判定与锚点的取用。
    @Test func anchorCases() throws {
        let cases = try Self.load().anchors
        #expect(!cases.isEmpty)
        for item in cases {
            var book = ImeAnchorBook()
            for (index, step) in item.steps.enumerated() {
                // 失败时指出是第几步。
                let label = "\(item.name)（第 \(index + 1) 步）"
                switch step.op {
                case "press":
                    book.press(try #require(step.point, "\(label)"))
                case "release":
                    guard case .recorded(let expected) = step.expected else {
                        Issue.record("\(label)：缺少 expected")
                        continue
                    }
                    let recorded = book.release(try #require(step.point, "\(label)"),
                                                window: WindowID(rawValue: try #require(step.window, "\(label)")),
                                                rect: try #require(step.rect, "\(label)"),
                                                scale: try #require(step.scale, "\(label)"))
                    #expect(recorded == expected, "\(label)")
                case "cancel":
                    book.cancel()
                case "retain":
                    let online = try #require(step.windows, "\(label)")
                    book.retain { online.contains($0.rawValue) }
                case "resolve":
                    var expected: ScreenPoint?
                    if case .point(let point) = step.expected { expected = point }
                    let actual = book.resolve(window: WindowID(rawValue: try #require(step.window, "\(label)")),
                                              rect: try #require(step.rect, "\(label)"))
                    #expect(Self.near(actual, expected), "\(label)：\(String(describing: actual))")
                default:
                    Issue.record("\(label)：不认识的操作 \(step.op)")
                }
            }
        }
    }

    /// 候选框的位置。
    @Test func placementCases() throws {
        let cases = try Self.load().placement
        #expect(!cases.isEmpty)
        for item in cases {
            let actual = ImePlacement.origin(anchor: item.anchor, size: item.size, area: item.area, scale: item.scale)
            #expect(Self.near(actual, item.expected), "\(item.name)：\(actual)")
        }
    }

    /// 允许摆放的范围。
    @Test func areaCases() throws {
        let cases = try Self.load().area
        #expect(!cases.isEmpty)
        for item in cases {
            let screens = item.screens.map {
                ScreenInfo(frame: $0.frame, visibleFrame: $0.visibleFrame, scale: $0.scale, isMain: $0.isMain)
            }
            #expect(ImePlacement.area(anchor: item.anchor, window: item.window, screens: screens) == item.expected,
                    "\(item.name)")
        }
    }
}
