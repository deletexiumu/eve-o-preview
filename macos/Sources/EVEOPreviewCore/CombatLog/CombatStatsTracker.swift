// SPDX-License-Identifier: GPL-3.0-or-later
//
// 战斗统计的计算（docs/design-combat-stats.md 第 3 节），对应 Windows 端的 combat_log/stats.rs。
// 每个角色一个 tracker，记下统计时长内的样本，按需要给出一份快照：
// - DPS 与维修量是「时长内的总和 ÷ 时长」，除数固定。开战后数值逐步爬到真实水平，不会因为第一轮齐射而虚高；
//   停火后逐步下降，最后一发过了统计时长，这一行就消失。
// - 单发 α 是时长内最大的一次命中，武器取同一次命中的，数字与图标说的是同一发。
// 时间是调用方给的单调时钟秒数（样本到达的时刻），不用日志里的整秒 UTC 时间，与战斗提醒相同。

import Foundation

/// 一个方向的伤害统计。
public struct DamageStat: Sendable, Equatable {
    /// 每秒伤害，四舍五入。
    public var dps: Int
    /// 统计时长内最大的一次命中。
    public var maxHit: Int
    /// 那次命中的武器名；日志没写时为 nil。
    public var weapon: String?

    /// 用各字段建一份统计。
    public init(dps: Int, maxHit: Int, weapon: String? = nil) {
        self.dps = dps
        self.maxHit = maxHit
        self.weapon = weapon
    }
}

/// 一个方向的远程维修，每秒维修量；没有样本的层为 nil。
public struct RepairStat: Sendable, Equatable {
    /// 护盾。
    public var shield: Int?
    /// 装甲。
    public var armor: Int?
    /// 结构。
    public var hull: Int?

    /// 用各层建一份统计。
    public init(shield: Int? = nil, armor: Int? = nil, hull: Int? = nil) {
        self.shield = shield
        self.armor = armor
        self.hull = hull
    }
}

/// 某一时刻的全部统计；没有样本的方向为 nil。
public struct CombatStatsSnapshot: Sendable, Equatable {
    /// 受到的伤害。
    public var incoming: DamageStat?
    /// 输出的伤害。
    public var outgoing: DamageStat?
    /// 受到的维修。
    public var repairsIn: RepairStat?
    /// 输出的维修。
    public var repairsOut: RepairStat?

    /// 用四项建一份快照。
    public init(incoming: DamageStat? = nil, outgoing: DamageStat? = nil,
                repairsIn: RepairStat? = nil, repairsOut: RepairStat? = nil) {
        self.incoming = incoming
        self.outgoing = outgoing
        self.repairsIn = repairsIn
        self.repairsOut = repairsOut
    }
}

/// 一个角色的滑动窗口。
public struct CombatStatsTracker: Sendable {
    /// 到达时刻与样本，按时间先后。
    private var entries: [(at: Double, sample: CombatSample)] = []

    /// 建一个空的窗口。
    public init() {}

    /// 记下一批在 `now` 到达的样本，并删掉已经超出统计时长的。
    public mutating func record(_ samples: [CombatSample], now: Double, window: Double) {
        entries.append(contentsOf: samples.map { (now, $0) })
        prune(now: now, window: window)
    }

    /// 删掉已经超出统计时长的样本。时间不会倒退，过期的总在最前面。
    public mutating func prune(now: Double, window: Double) {
        let expired = entries.prefix { now - $0.at >= window }.count
        if expired > 0 { entries.removeFirst(expired) }
    }

    /// 统计时长内是否一条样本也没有。
    public func isIdle(now: Double, window: Double) -> Bool {
        !entries.contains { now - $0.at < window }
    }

    /// `now` 时刻的统计。
    public func snapshot(now: Double, window: Double) -> CombatStatsSnapshot {
        let live = entries.lazy.filter { now - $0.at < window }.map(\.sample)
        // 先按方向分开，下面各算各的。
        let incoming = live.filter { $0.direction == .incoming }
        let outgoing = live.filter { $0.direction == .outgoing }
        return CombatStatsSnapshot(
            incoming: Self.damage(Array(incoming), window: window),
            outgoing: Self.damage(Array(outgoing), window: window),
            repairsIn: Self.repairs(Array(incoming), window: window),
            repairsOut: Self.repairs(Array(outgoing), window: window))
    }

    /// 一个方向的伤害。并列最大时取最晚的一次，武器随它。
    private static func damage(_ samples: [CombatSample], window: Double) -> DamageStat? {
        var total = 0
        var best: CombatSample?
        for sample in samples where sample.kind == .damage {
            total = saturatingSum(total, sample.amount)
            if sample.amount >= (best?.amount ?? 0) { best = sample }
        }
        return best.map { DamageStat(dps: rate(total, window), maxHit: $0.amount, weapon: $0.weapon) }
    }

    /// 一个方向的维修，三层分别算；三层都没有时为 nil。
    private static func repairs(_ samples: [CombatSample], window: Double) -> RepairStat? {
        func perSecond(_ layer: RepairLayer) -> Int? {
            let amounts = samples.filter { $0.kind == .repair(layer) }.map(\.amount)
            return amounts.isEmpty ? nil : rate(amounts.reduce(0, saturatingSum), window)
        }
        let stat = RepairStat(shield: perSecond(.shield), armor: perSecond(.armor), hull: perSecond(.hull))
        return stat == RepairStat() ? nil : stat
    }

    /// 总和除以时长，四舍五入（0.5 远离零，与 Rust 的 round() 相同）。超出 Int 范围的值夹到边界，不崩溃。
    private static func rate(_ total: Int, _ window: Double) -> Int {
        let value = (Double(total) / window).rounded()
        return Int(exactly: value) ?? (value > 0 ? .max : 0)
    }

    /// 相加，溢出时取 Int.max：日志里的数字解析时可能已经夹到上限。
    private static func saturatingSum(_ a: Int, _ b: Int) -> Int {
        let (sum, overflow) = a.addingReportingOverflow(b)
        return overflow ? .max : sum
    }
}
