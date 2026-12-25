// SPDX-License-Identifier: GPL-3.0-or-later
//
// 战斗统计的显示模型（docs/design-combat-stats.md 第 4 节），对应 Windows 端的 combat_log/present.rs。
// 由快照与设置得出缩略图左下角要画的各行：行的取舍、段的顺序、数字写法与颜色都在这里定，两端的渲染只管画。
// 标签只给出是哪一个（CombatStatsLabel），文字由渲染端按界面语言取，这里不依赖文案。

import Foundation

/// 一行开头的标签。
public enum CombatStatsLabel: String, Sendable {
    /// 承伤 DPS。
    case incomingDPS
    /// 输出 DPS。
    case outgoingDPS
    /// 受到的伤害（不显示 DPS、只显示单发时）。
    case incoming
    /// 输出的伤害（同上）。
    case outgoing
    /// 受到的维修。
    case repairIn
    /// 输出的维修。
    case repairOut
}

/// 一行里标签之后的一段。颜色是 `#RRGGBB`。
public enum CombatStatsSegment: Sendable, Equatable {
    /// 文字。
    case text(String, color: String)
    /// 图标。
    case glyph(CombatGlyph, color: String)
}

/// 一行。
public struct CombatStatsLine: Sendable, Equatable {
    /// 标签。
    public var label: CombatStatsLabel
    /// 标签的颜色。
    public var color: String
    /// 标签之后的各段。
    public var segments: [CombatStatsSegment]
}

/// 一个缩略图上要画的全部统计，至少有一行。
public struct CombatStatsDisplay: Sendable, Equatable {
    /// 各行，从上到下。
    public var lines: [CombatStatsLine]
    /// 设置的文字大小（点）。
    public var fontSize: Double
}

/// 由快照与设置得出显示模型。
public enum CombatStatsPresenter {
    /// 受到伤害的颜色。
    public static let incomingColor = "#FF7B72"
    /// 输出伤害的颜色。
    public static let outgoingColor = "#56D364"
    /// 护盾、装甲、结构维修的颜色。
    public static let shieldColor = "#58A6FF"
    public static let armorColor = "#F0A03C"
    public static let hullColor = "#E6E6E6"
    /// 放不下时文字最小缩到多大（点）。
    public static let minimumFontSize = 8.0

    /// 得出显示模型；没有任何行时返回 nil。`classify` 把武器名换成图标。
    public static func display(_ snapshot: CombatStatsSnapshot, settings: CombatStatsSettings,
                               classify: (String) -> CombatGlyph) -> CombatStatsDisplay? {
        // 行的顺序固定：承伤、输出、受到的维修、输出的维修；没有数据的行不占位。
        var lines: [CombatStatsLine] = []
        // 两个数字都关掉时整行不显示：单独一个图标没有意义。
        if settings.showDPS || settings.showSingleHit {
            if let stat = snapshot.incoming {
                lines.append(CombatStatsLine(label: settings.showDPS ? .incomingDPS : .incoming, color: incomingColor,
                                             segments: damageSegments(stat, incomingColor, settings, classify)))
            }
            if let stat = snapshot.outgoing {
                lines.append(CombatStatsLine(label: settings.showDPS ? .outgoingDPS : .outgoing, color: outgoingColor,
                                             segments: damageSegments(stat, outgoingColor, settings, classify)))
            }
        }
        if settings.showRepairs {
            if let stat = snapshot.repairsIn {
                lines.append(CombatStatsLine(label: .repairIn, color: incomingColor, segments: repairSegments(stat)))
            }
            if let stat = snapshot.repairsOut {
                lines.append(CombatStatsLine(label: .repairOut, color: outgoingColor, segments: repairSegments(stat)))
            }
        }
        return lines.isEmpty ? nil : CombatStatsDisplay(lines: lines, fontSize: settings.fontSize)
    }

    /// 伤害行的各段：DPS、单发、武器图标，按开关取舍。
    private static func damageSegments(_ stat: DamageStat, _ color: String, _ settings: CombatStatsSettings,
                                       _ classify: (String) -> CombatGlyph) -> [CombatStatsSegment] {
        var segments: [CombatStatsSegment] = []
        if settings.showDPS { segments.append(.text(compact(stat.dps), color: color)) }
        if settings.showSingleHit { segments.append(.text("α " + compact(stat.maxHit), color: color)) }
        // 日志没写武器（NPC 炮台）时不画图标，不猜。
        if settings.showWeaponIcon, let weapon = stat.weapon {
            segments.append(.glyph(classify(weapon), color: color))
        }
        return segments
    }

    /// 维修行的各段：护盾、装甲、结构，每层一个图标加一个数字，用这一层的颜色。
    private static func repairSegments(_ stat: RepairStat) -> [CombatStatsSegment] {
        let layers: [(Int?, CombatGlyph, String)] = [
            (stat.shield, .shield, shieldColor), (stat.armor, .armor, armorColor), (stat.hull, .hull, hullColor),
        ]
        return layers.flatMap { value, glyph, color -> [CombatStatsSegment] in
            guard let value else { return [] }
            return [.glyph(glyph, color: color), .text(compact(value), color: color)]
        }
    }

    /// 数字的紧凑写法：不到一万原样，之后用 k 与 M，一位小数。全用整数运算，两端结果一致。
    public static func compact(_ value: Int) -> String {
        /// 以「0.1 个单位」为单位四舍五入。
        func tenths(_ unit: Int) -> String {
            let (sum, overflow) = value.addingReportingOverflow(unit / 20)
            let t = (overflow ? Int.max : sum) / (unit / 10)
            return "\(t / 10).\(t % 10)"
        }
        if value < 10_000 { return String(value) }
        return value < 999_950 ? tenths(1_000) + "k" : tenths(1_000_000) + "M"
    }

    /// 量宽度时每个数字至少按这么多位预留：绝大多数伤害与 DPS 不超过四位。
    private static let reservedDigits = 4

    /// 量宽度时代替一个数字的写法：数字全换成 0，不足四位的补足四位；带小数点的（`12.3k`）只换不补。
    ///
    /// 数字每秒都在变。按实际内容决定标签长短与字号的话，宽度在临界处时整块会来回跳；按预留的宽度决定就只看缩略图大小。
    public static func reserved(_ text: String) -> String {
        let zeros = String(text.map { c -> Character in ("0"..."9").contains(c) ? "0" : c })
        if zeros.contains(".") { return zeros }
        let missing = max(reservedDigits - zeros.filter { $0 == "0" }.count, 0)
        return zeros + String(repeating: "0", count: missing)
    }

    /// 窄缩略图上怎么放下最宽的一行，返回是否换用短标签与文字大小。
    ///
    /// `full` 与 `short` 是按 `fontSize` 排版、数字按 `reserved` 预留时最宽一行的宽度（完整标签、短标签），`available` 是可用宽度，单位相同。
    /// 依次尝试：完整标签、短标签、等比缩小（按 0.5 向下取整，不低于 8；设置本来就更小时不放大）。还放不下就由渲染端裁掉。
    public static func fit(full: Double, short: Double, available: Double,
                           fontSize: Double) -> (usesShortLabels: Bool, fontSize: Double) {
        if full <= available { return (false, fontSize) }
        if short <= available || short <= 0 { return (true, fontSize) }
        let shrunk = (fontSize * max(available, 0) / short * 2).rounded(.down) / 2
        return (true, min(max(shrunk, minimumFontSize), fontSize))
    }

    /// 「预览统计」用的示例快照：四行都有数据，α 与图标也都能看到。
    public static let sampleSnapshot = CombatStatsSnapshot(
        incoming: DamageStat(dps: 386, maxHit: 1_204, weapon: "Scourge Heavy Missile"),
        outgoing: DamageStat(dps: 512, maxHit: 448, weapon: "Mega Pulse Laser II"),
        repairsIn: RepairStat(shield: 125, armor: 96),
        repairsOut: RepairStat(armor: 112, hull: 40))
}
