// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一致性测试：战斗统计（缩略图上的 DPS 提示），用例在 shared/fixtures/combat-stats，与 Windows 版共用。
// Windows 端的对应测试是 windows/crates/eveo-core/tests/shared_combat_stats.rs。
// 结果先换成与用例相同结构的字典再比较（NSDictionary 的相等是逐层比较），失败时能直接看到差在哪个字段。

import Foundation
import Testing
@testable import EVEOPreviewCore

/// 与 Windows 版共用的战斗统计用例。
struct SharedCombatStatsFixtureTests {
    private typealias Object = [String: Any]

    /// 仓库里 shared/ 下的一个文件。本文件在 macos/Tests/EVEOPreviewCoreTests，往上 4 级是仓库根目录。
    private static func shared(_ path: String) throws -> Data {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        return try Data(contentsOf: root.appendingPathComponent("shared").appendingPathComponent(path))
    }

    /// 一组用例；每组都不为空，免得改了键名后静默跳过。
    private static func cases(_ group: String) throws -> [Object] {
        let file = try JSONSerialization.jsonObject(with: shared("fixtures/combat-stats/cases.json")) as? Object
        let list = try #require(file?[group] as? [Object], "\(group) 不是数组")
        #expect(!list.isEmpty)
        return list
    }

    /// 比较两个 JSON 值；NSNull 与 nil 视为相同。
    private static func same(_ actual: Any?, _ expected: Any?) -> Bool {
        (actual ?? NSNull()) as? NSObject == (expected ?? NSNull()) as? NSObject
    }

    // MARK: - 与 JSON 的换算

    /// 样本换成用例的结构。
    private static func json(_ sample: CombatSample?) -> Any {
        guard let sample else { return NSNull() }
        var out: Object = ["direction": sample.direction.rawValue, "amount": sample.amount]
        switch sample.kind {
        case .damage: out["kind"] = "damage"
        case .repair(let layer):
            out["kind"] = "repair"
            out["layer"] = layer.rawValue
        }
        out["weapon"] = sample.weapon
        return out
    }

    /// 用例里的样本。
    private static func sample(_ v: Object) throws -> CombatSample {
        let direction = try #require((v["direction"] as? String).flatMap(CombatDirection.init))
        let layer = (v["layer"] as? String).flatMap(RepairLayer.init)
        return CombatSample(direction: direction, kind: layer.map { .repair($0) } ?? .damage,
                            amount: try #require(v["amount"] as? Int), weapon: v["weapon"] as? String)
    }

    /// 快照换成用例的结构（不含 idle）；没有的值写成 null。
    private static func json(_ s: CombatStatsSnapshot) -> Object {
        func damage(_ d: DamageStat?) -> Any {
            guard let d else { return NSNull() }
            return ["dps": d.dps, "maxHit": d.maxHit, "weapon": d.weapon as Any? ?? NSNull()] as Object
        }
        func repair(_ r: RepairStat?) -> Any {
            guard let r else { return NSNull() }
            return ["shield": r.shield as Any? ?? NSNull(), "armor": r.armor as Any? ?? NSNull(),
                    "hull": r.hull as Any? ?? NSNull()] as Object
        }
        return ["incoming": damage(s.incoming), "outgoing": damage(s.outgoing),
                "repairsIn": repair(s.repairsIn), "repairsOut": repair(s.repairsOut)]
    }

    /// 用例里的快照。
    private static func snapshot(_ v: Object) -> CombatStatsSnapshot {
        func damage(_ key: String) -> DamageStat? {
            (v[key] as? Object).map {
                DamageStat(dps: $0["dps"] as? Int ?? -1, maxHit: $0["maxHit"] as? Int ?? -1,
                           weapon: $0["weapon"] as? String)
            }
        }
        func repair(_ key: String) -> RepairStat? {
            (v[key] as? Object).map {
                RepairStat(shield: $0["shield"] as? Int, armor: $0["armor"] as? Int, hull: $0["hull"] as? Int)
            }
        }
        return CombatStatsSnapshot(incoming: damage("incoming"), outgoing: damage("outgoing"),
                                   repairsIn: repair("repairsIn"), repairsOut: repair("repairsOut"))
    }

    /// 显示模型换成用例的结构。
    private static func json(_ display: CombatStatsDisplay?) -> Any {
        guard let display else { return NSNull() }
        let lines = display.lines.map { line -> Object in
            let segments = line.segments.map { segment -> Object in
                switch segment {
                case .text(let text, let color): return ["text": text, "color": color]
                case .glyph(let glyph, let color): return ["glyph": glyph.rawValue, "color": color]
                }
            }
            return ["label": line.label.rawValue, "color": line.color, "segments": segments]
        }
        return ["fontSize": display.fontSize, "lines": lines] as Object
    }

    // MARK: - 用例

    /// 日志行 → 样本。
    @Test func samples() throws {
        for item in try Self.cases("samples") {
            let actual = Self.json(CombatSample.parse(try #require(item["line"] as? String)))
            #expect(Self.same(actual, item["expect"]), "\(item["name"] ?? "")：\(actual)")
        }
    }

    /// 滑动窗口的逐步快照。
    @Test func tracker() throws {
        for item in try Self.cases("tracker") {
            var tracker = CombatStatsTracker()
            for step in try #require(item["steps"] as? [Object]) {
                let window = try #require((step["window"] ?? item["window"]) as? Double)
                let at = try #require(step["at"] as? Double)
                let record = try (step["record"] as? [Object] ?? []).map(Self.sample)
                tracker.record(record, now: at, window: window)
                var actual = Self.json(tracker.snapshot(now: at, window: window))
                actual["idle"] = tracker.isIdle(now: at, window: window)
                #expect(Self.same(actual, step["expect"]), "\(item["name"] ?? "") @ \(at)：\(actual)")
            }
        }
    }

    /// 数字的紧凑写法。
    @Test func format() throws {
        for item in try Self.cases("format") {
            let value = try #require(item["value"] as? Int)
            #expect(CombatStatsPresenter.compact(value) == item["text"] as? String, "\(value)")
        }
    }

    /// 武器名 → 图标。
    @Test func classify() throws {
        for item in try Self.cases("classify") {
            let table = WeaponClassifier(classes: try #require(item["table"] as? [String: [String]]), sdeBuild: 1)
            let glyph = table.classify(try #require(item["weapon"] as? String))
            #expect(glyph.rawValue == item["expect"] as? String, "\(item["name"] ?? "")")
        }
    }

    /// 快照与设置 → 显示模型。
    @Test func present() throws {
        for item in try Self.cases("present") {
            let data = try JSONSerialization.data(withJSONObject: try #require(item["settings"]))
            let settings = try JSONDecoder().decode(CombatStatsSettings.self, from: data)
            let snapshot = Self.snapshot(try #require(item["snapshot"] as? Object))
            let actual = Self.json(CombatStatsPresenter.display(snapshot, settings: settings,
                                                                classify: WeaponClassifier().classify))
            #expect(Self.same(actual, item["expect"]), "\(item["name"] ?? "")：\(actual)")
        }
    }

    /// 量宽度时数字的预留写法。
    @Test func reserving() throws {
        for item in try Self.cases("reserved") {
            let text = try #require(item["text"] as? String)
            let expected = try #require(item["expect"] as? String)
            #expect(CombatStatsPresenter.reserved(text) == expected, "\(text)")
        }
    }

    /// 窄缩略图的标签与字号。
    @Test func fitting() throws {
        for item in try Self.cases("fit") {
            func number(_ key: String) throws -> Double { try #require(item[key] as? Double) }
            let actual = CombatStatsPresenter.fit(full: try number("full"), short: try number("short"),
                                                  available: try number("available"), fontSize: try number("fontSize"))
            #expect(actual.usesShortLabels == item["shortLabels"] as? Bool, "\(item["name"] ?? "")")
            #expect(actual.fontSize == item["expect"] as? Double, "\(item["name"] ?? "")")
        }
    }

    /// 图标的几何与基准文件逐个相同。
    @Test func glyphs() throws {
        let file = try #require(try JSONSerialization.jsonObject(
            with: Self.shared("fixtures/combat-stats/glyphs.json")) as? [String: [Object]])
        #expect(Set(file.keys) == Set(CombatGlyph.allCases.map(\.rawValue)))
        func pairs(_ points: [GlyphPoint]) -> [[Double]] { points.map { [$0.x, $0.y] } }
        for glyph in CombatGlyph.allCases {
            let actual = glyph.shapes.map { shape -> Object in
                switch shape {
                case .line(let points): return ["line": pairs(points)]
                case .poly(let points): return ["poly": pairs(points)]
                case .ring(let c, let radius): return ["ring": [c.x, c.y, radius]]
                case .dot(let c, let radius): return ["dot": [c.x, c.y, radius]]
                }
            }
            #expect(Self.same(actual, file[glyph.rawValue]), "\(glyph.rawValue)：\(actual)")
        }
    }

    /// 随附的武器数据能读；已由 SDE 生成时，凡是关键词能命中的名称，关键词的结论必须与数据一致。
    @Test func bundledWeaponsAgreeWithKeywords() throws {
        let table = WeaponClassifier(json: try Self.shared("static/eve-weapons.json"))
        guard table.sdeBuild != 0 else { return }
        let wrong = table.entries.filter { name, glyph in
            WeaponClassifier.byKeyword(name).map { $0 != glyph } ?? false
        }
        #expect(wrong.isEmpty, "\(wrong)")
    }

    /// 内容损坏或格式不认识的数据文件得到空表，归类退回关键词。
    @Test func unreadableWeaponsFallBack() {
        for text in ["", "{}", #"{"format":2,"sdeBuild":1,"classes":{"drone":["Warrior II"]}}"#] {
            let table = WeaponClassifier(json: Data(text.utf8))
            #expect(table == WeaponClassifier())
            #expect(table.classify("Warrior II") == .other)
            #expect(table.classify("Nova Rocket") == .missile)
        }
    }
}
