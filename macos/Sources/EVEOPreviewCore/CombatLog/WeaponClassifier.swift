// SPDX-License-Identifier: GPL-3.0-or-later
//
// 武器名到图标的归类（docs/design-combat-stats.md 第 6 节），对应 Windows 端的 combat_log/weapons.rs。
// 先查 shared/static/eve-weapons.json（由 SDE 生成，8 种语言的炮台、弹药与无人机名），
// 查不到时按英文与中文的关键词猜，再不行用通用图标。不联网，也不用官方的物品图。

import Foundation

/// 武器名到图标的表。
public struct WeaponClassifier: Sendable, Equatable {
    /// 认识的数据文件格式版本。
    public static let currentFormat = 1

    /// 小写的物品名 → 图标。
    public private(set) var entries: [String: CombatGlyph] = [:]
    /// 数据来自哪个 SDE 版本；0 表示没有数据。
    public private(set) var sdeBuild = 0

    /// 数据文件的结构。
    private struct File: Decodable {
        /// 格式版本。
        let format: Int
        /// SDE 版本；0 表示还没有生成过的占位文件。
        let sdeBuild: Int?
        /// 类别名 → 物品名（各语言混在一起）。
        let classes: [String: [String]]?
    }

    /// 建一个空表，归类只靠关键词。
    public init() {}

    /// 由「类别名 → 物品名」建表；不认识的类别名忽略。
    public init(classes: [String: [String]], sdeBuild: Int) {
        self.sdeBuild = sdeBuild
        for (name, items) in classes {
            guard let glyph = CombatGlyph(rawValue: name) else { continue }
            for item in items { entries[Self.normalized(item)] = glyph }
        }
    }

    /// 读数据文件的内容。内容损坏或格式不认识时得到空表，归类退回关键词。
    public init(json: Data) {
        guard let file = try? JSONDecoder().decode(File.self, from: json), file.format == Self.currentFormat else {
            self.init()
            return
        }
        self.init(classes: file.classes ?? [:], sdeBuild: file.sdeBuild ?? 0)
    }

    /// 一个武器名的图标：先查表，再按关键词，都不行时是通用图标。
    public func classify(_ weapon: String) -> CombatGlyph {
        let name = Self.normalized(weapon)
        return entries[name] ?? Self.byKeyword(name) ?? .other
    }

    /// 关键词，按顺序比较，先中先得。顺序有讲究：
    /// - 立体炸弹（smartbomb）要排在炸弹（bomb）前面；法文、西班牙文的立体炸弹名里也含 bomb，一并列出；
    /// - 中文的混合炮有「疾速加农炮」「阳极中子加农炮」等叫法，要排在射弹炮前面。
    private static let keywords: [(CombatGlyph, [String])] = [
        (.smartbomb, [
            "smartbomb", "立体炸弹", "bombe de proximité", "bombe intelligente", "bomba inteligente",
            "microbomb", "micro degenerative", "micro rudimentary",
        ]),
        (.missile, ["missile", "rocket", "torpedo", "bomb", "导弹", "鱼雷", "火箭"]),
        (.energy, ["laser", "激光"]),
        (.hybrid, [
            "blaster", "railgun", "磁轨", "疝气", "疾速", "飞速",
            "中子加农", "电子加农", "离子加农", "相位加农",
        ]),
        (.projectile, ["autocannon", "artillery", "howitzer", "加农", "火炮", "榴弹"]),
        (.entropic, ["disintegrator", "熵能"]),
        (.vorton, ["vorton", "电弧弦"]),
    ]

    /// 按关键词归类；`name` 应是小写。没有匹配的关键词时返回 nil。
    public static func byKeyword(_ name: String) -> CombatGlyph? {
        keywords.first { $0.1.contains { name.contains($0) } }?.0
    }

    /// 比较用的写法：去掉首尾空白，转小写；不换行空格（SDE 的法文、西班牙文名里有）换成普通空格。
    private static func normalized(_ name: String) -> String {
        name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            .replacingOccurrences(of: "\u{a0}", with: " ")
    }
}
