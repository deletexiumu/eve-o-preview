// SPDX-License-Identifier: GPL-3.0-or-later
//
// 后台限帧的换算与校准（docs/design-fps-limit.md 4.2 节），纯逻辑。
//
// 限帧靠周期性地暂停客户端进程：每 9 毫秒让它运行一小段，其余时间停着。运行多久由「每帧成本」算出，
// 即每出一帧要让进程运行多少毫秒。成本因机器、场景而异，所以按实际画出的帧数不断校准。

import Foundation

/// 一个客户端的脉冲。
public struct PulsePlan: Sendable, Equatable {
    /// 每个周期运行多少毫秒。
    public var runMilliseconds: Double
    /// 是否压在下限：算出的运行时间比下限还短，实际帧数会高于目标。
    public var isAtFloor: Bool

    /// 用运行时间与是否压在下限建一个脉冲。
    public init(runMilliseconds: Double, isAtFloor: Bool) {
        self.runMilliseconds = runMilliseconds
        self.isAtFloor = isAtFloor
    }
}

/// 目标帧数到脉冲的换算。
public enum PulseMath {
    /// 周期，单位毫秒。必须短于 CoreAudio 的 10 毫秒周期，否则客户端的音频线程会超时（事实 F3）。
    public static let periodMilliseconds = 9.0
    /// 每个周期最少运行多久：再短的话，进程刚被唤醒就又停下，音频回调也可能来不及执行。
    public static let minimumRun = 0.45
    /// 每个周期最多运行多久。算出的值更长时也压在这里，不改成不限：成本偏高时要靠继续测量才降得回来。
    public static let maximumRun = 8.2

    /// 目标帧数与每帧成本对应的脉冲。算不出来（成本不是有效的数）时返回 nil，不暂停。
    public static func plan(fps: Int, costMilliseconds: Double) -> PulsePlan? {
        // 占空比 = 每秒要出的帧数 × 每帧要运行的毫秒数 ÷ 1000。
        let run = periodMilliseconds * Double(fps) * costMilliseconds / 1000
        guard run.isFinite else { return nil }
        return PulsePlan(runMilliseconds: min(max(run, minimumRun), maximumRun), isAtFloor: run < minimumRun)
    }
}

/// 一个客户端的每帧成本估计。
public struct FrameCostEstimator: Sendable, Equatable {
    /// 初值，单位毫秒：2026-12-26 在 M4 Pro 上三开时，两个客户端校准后分别是 24 与 21。
    /// 每周期运行不到约 2 毫秒时，同样的一帧要花更多时间（1.08 毫秒时 34，0.54 毫秒时 45），由校准补上。
    public static let initialCost = 22.0
    /// 成本的范围。上限同时是保险：测量出错时占空比也不会一路涨到等于不限。
    public static let costRange: ClosedRange<Double> = 2...60
    /// 误差在这个比例以内时不调，免得来回抖动。目标 10 帧时一段测量只数到约 40 帧，
    /// 实测各段之间本来就有一成多的波动，再严就会追着波动调。
    static let tolerance = 0.15
    /// 按误差的几次方调整。运行时间很短时，帧数掉得比运行时间快（约 1.6～1.9 次方），
    /// 按误差原样调会过头，在目标上下来回跳。
    static let damping = 0.6
    /// 收敛之前与之后，单次调整最多几倍。
    static let coarseStep = 2.0
    static let fineStep = 1.25
    /// 目标超过捕获帧率的这个比例时，「偏低」不可信：捕获流本身数不到那么多。
    static let measurableShare = 0.5

    /// 当前估计，单位毫秒。
    public private(set) var cost = FrameCostEstimator.initialCost
    /// 是否已经收敛（最近测到的帧数在误差以内，或已经压在下限）。
    public private(set) var isConverged = false
    /// 连续几个窗口偏低。
    private var lowStreak = 0

    /// 用初值建一个估计。
    public init() {}

    /// 目标变了：成本沿用，重新等收敛。
    public mutating func targetChanged() {
        isConverged = false
        lowStreak = 0
    }

    /// 记一个干净窗口的实际帧数，按比例调整成本。
    ///
    /// - Parameters:
    ///   - actual: 实际画出的帧数。可以是 0：运行时间太短时，几秒里可能一帧都画不完。
    ///   - target: 目标帧数。
    ///   - captureFPS: 窗口期间捕获流的帧率上限。
    ///   - isAtFloor: 运行时间是否已经压在下限。
    /// - Returns: 这一段是否已经达标（误差以内，或已经压在下限），不需要再调。
    @discardableResult
    public mutating func observe(actual: Double, target: Int, captureFPS: Int, isAtFloor: Bool) -> Bool {
        guard actual.isFinite, actual >= 0, target > 0 else { return false }
        let ratio = actual / Double(target)
        let step = isConverged ? Self.fineStep : Self.coarseStep
        if ratio > 1 + Self.tolerance {
            lowStreak = 0
            // 已经压在下限：再调低成本也不会让它少运行，只会积累误差。
            if isAtFloor {
                isConverged = true
                return true
            }
            adjust(by: 1 / min(pow(ratio, Self.damping), step))
        } else if ratio < 1 - Self.tolerance {
            guard Double(target) < Double(captureFPS) * Self.measurableShare else { return false }
            lowStreak += 1
            // 收敛之后要连续两个窗口都偏低才调高，偶尔一次卡顿不算。
            if lowStreak >= (isConverged ? 2 : 1) { adjust(by: min(pow(1 / ratio, Self.damping), step)) }
        } else {
            lowStreak = 0
            isConverged = true
            return true
        }
        return false
    }

    /// 乘上倍数并夹到范围内。
    private mutating func adjust(by factor: Double) {
        cost = min(max(cost * factor, Self.costRange.lowerBound), Self.costRange.upperBound)
    }
}
