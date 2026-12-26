// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「限制前后对比」的状态机（docs/design-fps-limit.md 3.2 节），纯逻辑，与 Windows 端的
// eveo-core/src/load/comparison.rs 行为相同，共用用例在 shared/fixtures/load/。
//
// 先强制不限，等负载稳定后测 10 秒；再强制限制，等稳定后再测 10 秒；最后给出每个客户端与合计的前后平均值。

import Foundation

/// 对比的一次运行。
public struct LoadComparison: Sendable, Equatable {
    /// 阶段。
    public enum Phase: String, Sendable, Equatable {
        /// 已取消限制，等负载稳定。
        case settleBefore
        /// 测不限时的负载。
        case before
        /// 已开始限制，等负载稳定。
        case settleAfter
        /// 测限制时的负载。
        case after
    }

    /// 中止的原因。
    public enum AbortReason: String, Sendable, Equatable {
        /// 用户取消或离开了页面。
        case cancelled
        /// 途中有客户端启动或退出。
        case clientsChanged
        /// 途中切换了客户端：前后受限的不是同一批，比较没有意义。
        case activeChanged
        /// 限制一直没有生效（驱动写入失败、守护进程起不来）。
        case notApplied
    }

    /// 推进一次的输入。
    public struct Tick: Sendable, Equatable {
        /// 当前时刻（单调时钟秒数）。
        public var now: Double
        /// 在线客户端的 PID。
        public var clients: Set<Int32>
        /// 正在使用的客户端。
        public var active: Int32?
        /// 本阶段要求的状态（不限或限制）是否已经生效。
        public var isApplied: Bool
        /// 限制的效果是否已经稳定；没有校准过程的平台恒为真。
        public var isConverged: Bool
        /// 过去一秒的样本。
        public var samples: [Int32: LoadSample]

        /// 用各字段建一次输入。
        public init(now: Double, clients: Set<Int32>, active: Int32?, isApplied: Bool, isConverged: Bool,
                    samples: [Int32: LoadSample]) {
            self.now = now
            self.clients = clients
            self.active = active
            self.isApplied = isApplied
            self.isConverged = isConverged
            self.samples = samples
        }
    }

    /// 前后两个平均值。
    public struct Pair: Sendable, Equatable {
        /// 不限时的平均值。
        public var before: LoadSample
        /// 限制时的平均值。
        public var after: LoadSample
    }

    /// 结果。
    public struct Outcome: Sendable, Equatable {
        /// 每个客户端。
        public var clients: [Int32: Pair]
        /// 全部客户端之和。
        public var total: Pair
    }

    /// 推进之后的情况。
    public enum Progress: Sendable, Equatable {
        /// 还在进行。
        case running
        /// 测完了。
        case finished(Outcome)
        /// 中止，没有结果。
        case aborted(AbortReason)
    }

    /// 生效后至少稳定多久，单位秒。
    public static let settleSeconds = 3.0
    /// 等校准收敛的上限：过了还没收敛也开始测。
    public static let settleLimit = 15.0
    /// 每一段测多久。
    public static let measureSeconds = 10.0
    /// 状态多久没有生效就放弃。
    public static let applyTimeout = 20.0

    /// 当前阶段。
    public private(set) var phase: Phase = .settleBefore
    /// 开始时在线的客户端。
    private let clients: Set<Int32>
    /// 开始时正在使用的客户端。
    private let active: Int32?
    /// 当前阶段的开始时刻。
    private var phaseStartedAt: Double
    /// 稳定阶段里，状态生效的时刻。
    private var appliedAt: Double?
    /// 两段各自收到的样本。
    private var beforeSamples: [Int32: [LoadSample]] = [:]
    private var afterSamples: [Int32: [LoadSample]] = [:]

    /// 从 `now` 开始对比这些客户端。
    public init(now: Double, clients: Set<Int32>, active: Int32?) {
        self.clients = clients
        self.active = active
        phaseStartedAt = now
    }

    /// 本阶段要求的状态：前两段强制不限，后两段强制限制。
    public var limitOverride: Bool {
        phase == .settleAfter || phase == .after
    }

    /// 完成的比例（0～1），供进度条使用。稳定阶段按最短时间估计，等待收敛时停在该段的末尾。
    public func fraction(now: Double) -> Double {
        let elapsed = max(0, now - phaseStartedAt)
        let settle = Self.settleSeconds
        let measure = Self.measureSeconds
        let done: Double
        switch phase {
        case .settleBefore: done = min(elapsed, settle)
        case .before: done = settle + min(elapsed, measure)
        case .settleAfter: done = settle + measure + min(elapsed, settle)
        case .after: done = 2 * settle + measure + min(elapsed, measure)
        }
        return done / (2 * (settle + measure))
    }

    /// 推进一次，每秒随样本调用。
    public mutating func advance(_ tick: Tick) -> Progress {
        guard tick.clients == clients else { return .aborted(.clientsChanged) }
        guard tick.active == active else { return .aborted(.activeChanged) }
        switch phase {
        case .settleBefore, .settleAfter:
            return settle(tick)
        case .before, .after:
            return measure(tick)
        }
    }

    /// 稳定阶段：从状态生效时起算，够久并且已收敛（或等到上限）后进入测量。
    private mutating func settle(_ tick: Tick) -> Progress {
        guard tick.isApplied else {
            appliedAt = nil
            return tick.now - phaseStartedAt > Self.applyTimeout ? .aborted(.notApplied) : .running
        }
        let since = appliedAt ?? tick.now
        appliedAt = since
        let elapsed = tick.now - since
        if elapsed >= Self.settleLimit || (elapsed >= Self.settleSeconds && tick.isConverged) {
            enter(phase == .settleBefore ? .before : .after, at: tick.now)
        }
        return .running
    }

    /// 测量阶段：收集样本，时间到了换阶段或给出结果。
    private mutating func measure(_ tick: Tick) -> Progress {
        for (pid, sample) in tick.samples where clients.contains(pid) {
            if phase == .before {
                beforeSamples[pid, default: []].append(sample)
            } else {
                afterSamples[pid, default: []].append(sample)
            }
        }
        guard tick.now - phaseStartedAt >= Self.measureSeconds else { return .running }
        if phase == .before {
            enter(.settleAfter, at: tick.now)
            return .running
        }
        return .finished(outcome())
    }

    /// 换阶段。
    private mutating func enter(_ next: Phase, at now: Double) {
        phase = next
        phaseStartedAt = now
        appliedAt = nil
    }

    /// 两段都有样本的客户端各求平均，再求和。
    private func outcome() -> Outcome {
        var pairs: [Int32: Pair] = [:]
        for pid in clients {
            guard let before = Self.average(beforeSamples[pid]), let after = Self.average(afterSamples[pid]) else { continue }
            pairs[pid] = Pair(before: before, after: after)
        }
        return Outcome(clients: pairs, total: Pair(before: .total(pairs.values.map(\.before)),
                                                   after: .total(pairs.values.map(\.after))))
    }

    /// 平均值。GPU 与帧数只在读到的样本里求平均；没有样本时返回 nil。
    static func average(_ samples: [LoadSample]?) -> LoadSample? {
        guard let samples, !samples.isEmpty else { return nil }
        let count = Double(samples.count)
        let mean = { (values: [Double]) -> Double? in
            values.isEmpty ? nil : values.reduce(0, +) / Double(values.count)
        }
        let memory = samples.reduce(0.0) { $0 + Double($1.memoryBytes) } / count
        return LoadSample(cpu: samples.reduce(0) { $0 + $1.cpu } / count, gpu: mean(samples.compactMap(\.gpu)),
                          memoryBytes: UInt64(memory), fps: mean(samples.compactMap(\.fps)))
    }

    /// 变化率，-0.4 表示降了四成。原来就接近 0（小于 0.5）时没有意义，返回 nil。
    public static func change(from before: Double?, to after: Double?) -> Double? {
        guard let before, let after, before >= 0.5 else { return nil }
        return (after - before) / before
    }
}
