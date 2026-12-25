// SPDX-License-Identifier: GPL-3.0-or-later
//
// 由一行游戏日志得出一条战斗统计的样本（docs/design-combat-stats.md 第 2 节），对应 Windows 端的 combat_log/sample.rs。
// - 伤害：方向与数字沿用 CombatLogParser 的归类，另外取出行尾的武器名。
// - 远程维修：两个方向的数字颜色相同（ffccff66），方向与护盾、装甲、结构只能按数字后面的短语判断（CombatLogCatalog）。
// - 数字为 0 的命中与维修、未命中、能量中和、认不出短语的维修行都不产生样本：宁可漏计，不误计。
// 提醒走的是 CombatAlertRules.events，与这里互不影响。

import Foundation

/// 伤害或维修的方向。
public enum CombatDirection: String, Sendable, Codable {
    /// 本角色受到。
    case incoming
    /// 本角色输出。
    case outgoing
}

/// 远程维修作用的层。
public enum RepairLayer: String, Sendable, Codable {
    /// 护盾。
    case shield
    /// 装甲。
    case armor
    /// 结构。
    case hull
}

/// 样本的种类。
public enum CombatSampleKind: Sendable, Equatable {
    /// 伤害。
    case damage
    /// 远程维修，关联值是哪一层。
    case repair(RepairLayer)
}

/// 一条样本：一次命中或一次维修。
public struct CombatSample: Sendable, Equatable {
    /// 方向。
    public var direction: CombatDirection
    /// 种类。
    public var kind: CombatSampleKind
    /// 数字，总是大于 0。
    public var amount: Int
    /// 武器名（弹药、炮台或无人机的名字，按客户端语言）；维修与没写武器的行为 nil。
    public var weapon: String?

    /// 用各字段建一条样本。
    public init(direction: CombatDirection, kind: CombatSampleKind, amount: Int, weapon: String? = nil) {
        self.direction = direction
        self.kind = kind
        self.amount = amount
        self.weapon = weapon
    }

    /// 解析一行。不产生样本的行返回 nil。
    public static func parse(_ line: String) -> CombatSample? {
        guard let parts = CombatLogParser.split(line), parts.category == "combat" else { return nil }
        switch CombatLogParser.classifyCombat(parts.body) {
        case .incomingDamage(let amount):
            return damage(.incoming, amount, body: parts.body)
        case .outgoingDamage(let amount):
            return damage(.outgoing, amount, body: parts.body)
        case .otherCombat:
            return repair(parts.body)
        case .incomingMiss, .outgoingMiss, .other:
            return nil
        }
    }

    // MARK: - 内部

    /// 伤害样本；数字为 0 时没有。
    private static func damage(_ direction: CombatDirection, _ amount: Int, body: String) -> CombatSample? {
        guard amount > 0 else { return nil }
        return CombatSample(direction: direction, kind: .damage, amount: amount, weapon: weaponName(body))
    }

    /// 远程维修的行：颜色对、数字大于 0、数字后面是认识的短语时才算。
    private static func repair(_ body: String) -> CombatSample? {
        guard let lead = CombatLogParser.leadingNumber(body), lead.amount > 0,
              lead.color == CombatLogCatalog.repairColor else { return nil }
        var rest = Substring(CombatLogParser.plainText(body).lowercased())
        // 中文的短语紧跟数字，英文等之间有空格，所以连空格一起去掉。
        while let c = rest.unicodeScalars.first,
              CombatLogParser.isDigit(c) || CombatLogParser.digitSeparators.contains(c) || c == " " {
            rest = Substring(rest.unicodeScalars.dropFirst())
        }
        guard let match = CombatLogCatalog.repairPhrases.first(where: { rest.hasPrefix($0.phrase) }) else { return nil }
        return CombatSample(direction: match.direction, kind: .repair(match.layer), amount: lead.amount)
    }

    /// 取伤害行的武器名。行尾的形式是「…目标</b>… - 武器* - 命中质量」；NPC 炮台只有「 - 命中质量」。
    ///
    /// 1. 只看最后一个 `</b>` 之后的部分：目标名里可能有「 - 」，它总在 `</b>` 之前。
    /// 2. 按「 - 」切段，两段以上时第一段是武器；只有一段时，带星号或 `<localized hint>` 才是武器，否则是命中质量。
    /// 3. 有 hint 时取它（英文名，最可靠），否则去掉名字末尾表示「已翻译」的星号。
    static func weaponName(_ body: String) -> String? {
        guard let close = body.range(of: "</b>", options: [.caseInsensitive, .backwards]) else { return nil }
        let tail = String(body[close.upperBound...])
        let hint = localizedHint(tail)
        let text = String(CombatLogParser.plainText(tail).drop { $0 == "-" || $0 == " " })
        let segments = text.components(separatedBy: " - ")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        guard let first = segments.first else { return nil }
        if segments.count == 1, !first.hasSuffix("*"), hint == nil { return nil }
        let name = hint ?? withoutMarker(first)
        return name.isEmpty ? nil : name
    }

    /// 第一个 `<localized hint="…">` 里的英文名；没有或为空时返回 nil。
    private static func localizedHint(_ markup: String) -> String? {
        guard let open = markup.range(of: "<localized hint=\"", options: .caseInsensitive),
              let end = markup[open.upperBound...].firstIndex(of: "\"") else { return nil }
        let name = withoutMarker(String(markup[open.upperBound..<end]))
        return name.isEmpty ? nil : name
    }

    /// 去掉末尾的星号与首尾空白。
    private static func withoutMarker(_ name: String) -> String {
        var rest = Substring(name)
        while rest.last == "*" { rest = rest.dropLast() }
        return rest.trimmingCharacters(in: .whitespaces)
    }
}

/// 一个角色在一次读取里得到的样本。
public struct CombatSampleBatch: Sendable, Equatable {
    /// 日志文件头里的收听者（角色名）。
    public var character: String
    /// 样本，按日志里的顺序。
    public var samples: [CombatSample]

    /// 用角色名与样本建一批。
    public init(character: String, samples: [CombatSample]) {
        self.character = character
        self.samples = samples
    }
}
