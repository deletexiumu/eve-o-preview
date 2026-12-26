// SPDX-License-Identifier: GPL-3.0-or-later
//
// 后台限帧的规则（docs/design-fps-limit.md 4.1、4.2、4.5 节）：限哪些客户端、运行多久、怎样校准、配置的读写。

import Foundation
import Testing
@testable import EVEOPreviewCore

/// 限制哪些客户端。
struct PacingPlannerTests {
    /// 三个早已启动的客户端，前台是 1。
    private func input(front: FrontmostContext = .client(pid: 1)) -> PacingInput {
        PacingInput(clients: [1, 2, 3].map { PacingClient(pid: $0, age: 3600) }, frontmost: front,
                    lastActivePID: 1, hoveredPID: nil, grants: [:], now: 100)
    }

    @Test("前台客户端不限，其余都限")
    func foreground() {
        #expect(PacingPlanner.pacedPIDs(input()) == [2, 3])
        #expect(PacingPlanner.pacedPIDs(input(front: .client(pid: 3))) == [1, 2])
    }

    @Test("前台不是客户端时，最近用过的那个不限")
    func lastActive() {
        #expect(PacingPlanner.pacedPIDs(input(front: .other)) == [2, 3])
        #expect(PacingPlanner.pacedPIDs(input(front: .selfApp)) == [2, 3])
        var none = input(front: .other)
        none.lastActivePID = nil
        #expect(PacingPlanner.pacedPIDs(none) == [1, 2, 3])
    }

    @Test("悬停的客户端与刚要切换到的客户端不限，放行到期后恢复")
    func hoverAndGrant() {
        var value = input()
        value.hoveredPID = 2
        #expect(PacingPlanner.pacedPIDs(value) == [3])
        value.grants = [3: 101]
        #expect(PacingPlanner.pacedPIDs(value) == [])
        value.now = 101
        #expect(PacingPlanner.pacedPIDs(value) == [3])
    }

    @Test("启动不到一分钟的客户端不限；读不到运行时长时照常限")
    func startup() {
        var value = input()
        value.clients = [PacingClient(pid: 1, age: 3600), PacingClient(pid: 2, age: 59), PacingClient(pid: 3, age: 60),
                         PacingClient(pid: 4, age: nil)]
        #expect(PacingPlanner.pacedPIDs(value) == [3, 4])
    }
}

/// 运行多久与校准。
struct PulseMathTests {
    @Test("目标帧数到运行时间")
    func plan() throws {
        // 10 帧 × 6 毫秒 = 每秒运行 60 毫秒，每 9 毫秒运行 0.54 毫秒。
        let plan = try #require(PulseMath.plan(fps: 10, costMilliseconds: 6))
        #expect(abs(plan.runMilliseconds - 0.54) < 0.0001)
        #expect(!plan.isAtFloor)
    }

    @Test("太短时压在下限，太长时压在上限")
    func bounds() throws {
        let floor = try #require(PulseMath.plan(fps: 5, costMilliseconds: 3))
        #expect(floor.runMilliseconds == PulseMath.minimumRun)
        #expect(floor.isAtFloor)
        // 不能变成不限：不在名单里就不再测量，偏高的成本永远降不回来。
        #expect(PulseMath.plan(fps: 60, costMilliseconds: 25)?.runMilliseconds == PulseMath.maximumRun)
        #expect(PulseMath.plan(fps: 60, costMilliseconds: .nan) == nil)
    }

    /// 模拟一个真实成本固定的客户端，返回收敛时的估计与用了几个窗口。
    private func converge(trueCost: Double, fps: Int) -> (cost: Double, windows: Int)? {
        var estimator = FrameCostEstimator()
        for window in 1...20 {
            guard let plan = PulseMath.plan(fps: fps, costMilliseconds: estimator.cost) else { return nil }
            // 实际帧数 = 每秒的运行时间 ÷ 真实成本。
            let actual = plan.runMilliseconds / PulseMath.periodMilliseconds * 1000 / trueCost
            estimator.observe(actual: actual, target: fps, captureFPS: 60, isAtFloor: plan.isAtFloor)
            if estimator.isConverged { return (estimator.cost, window) }
        }
        return nil
    }

    @Test("成本估高或估低时几个窗口内收敛", arguments: [8, 15, 30, 45, 55])
    func converges(trueCost: Double) throws {
        let result = try #require(converge(trueCost: trueCost, fps: 10))
        #expect(abs(result.cost - trueCost) / trueCost < 0.18)
        #expect(result.windows <= 5)
    }

    /// 真实客户端每周期运行多少毫秒、每秒画出多少帧（2026-12-26 实测，设计文档 4.2 节的表）。
    private static let measured: [(run: Double, fps: Double)] = [(0, 0), (0.54, 1.3), (1.08, 3.5), (2.25, 12), (3.6, 19), (5.4, 28.1), (9, 42.1)]

    /// 在实测的点之间按直线取值。
    private static func measuredFPS(run: Double) -> Double {
        guard let index = measured.indices.dropFirst().first(where: { measured[$0].run >= run }) else { return 42.1 }
        let (low, high) = (measured[index - 1], measured[index])
        return low.fps + (high.fps - low.fps) * (run - low.run) / (high.run - low.run)
    }

    @Test("按真实客户端的曲线，三段测量内收敛，不来回振荡", arguments: [5, 8, 10, 15, 20, 28])
    func convergesOnMeasuredCurve(fps: Int) throws {
        var estimator = FrameCostEstimator()
        for _ in 0..<3 where !estimator.isConverged {
            let plan = try #require(PulseMath.plan(fps: fps, costMilliseconds: estimator.cost))
            estimator.observe(actual: Self.measuredFPS(run: plan.runMilliseconds), target: fps, captureFPS: 60,
                              isAtFloor: plan.isAtFloor)
        }
        #expect(estimator.isConverged)
    }

    @Test("成本被误调到上限后，高目标帧数下也能降回来")
    func recoversFromUpperBound() throws {
        var estimator = FrameCostEstimator()
        // 画面静止：数到的帧数一直很少，成本涨到上限。
        for _ in 0..<50 { estimator.observe(actual: 0.5, target: 20, captureFPS: 60, isAtFloor: false) }
        #expect(estimator.cost == FrameCostEstimator.costRange.upperBound)
        // 画面动起来后按真实成本 15 毫秒出帧，捕获流最多数到 60。
        for _ in 0..<20 {
            let plan = try #require(PulseMath.plan(fps: 20, costMilliseconds: estimator.cost))
            let actual = min(plan.runMilliseconds / PulseMath.periodMilliseconds * 1000 / 15, 60)
            estimator.observe(actual: actual, target: 20, captureFPS: 60, isAtFloor: plan.isAtFloor)
        }
        #expect(abs(estimator.cost - 15) / 15 < 0.18)
    }

    @Test("压在下限时算作收敛，成本不再往下调")
    func floorConverges() {
        var estimator = FrameCostEstimator()
        estimator.observe(actual: 30, target: 5, captureFPS: 60, isAtFloor: true)
        #expect(estimator.isConverged)
        #expect(estimator.cost == FrameCostEstimator.initialCost)
    }

    @Test("收敛后偶尔一次偏低不调，连续两次才调")
    func lowStreak() {
        var estimator = FrameCostEstimator()
        estimator.observe(actual: 10, target: 10, captureFPS: 60, isAtFloor: false)
        #expect(estimator.isConverged)
        estimator.observe(actual: 5, target: 10, captureFPS: 60, isAtFloor: false)
        #expect(estimator.cost == FrameCostEstimator.initialCost)
        estimator.observe(actual: 5, target: 10, captureFPS: 60, isAtFloor: false)
        #expect(abs(estimator.cost - FrameCostEstimator.initialCost * 1.25) < 0.0001)
    }

    @Test("画面静止、捕获流数不到目标帧数时不会一路调高")
    func unmeasurable() {
        var estimator = FrameCostEstimator()
        // 目标 10 超过捕获帧率 15 的一半：偏低不可信。
        estimator.observe(actual: 7, target: 10, captureFPS: 15, isAtFloor: false)
        #expect(estimator.cost == FrameCostEstimator.initialCost)
        // 一直偏低也不会超过上限。
        for _ in 0..<50 { estimator.observe(actual: 0.5, target: 10, captureFPS: 60, isAtFloor: false) }
        #expect(estimator.cost == FrameCostEstimator.costRange.upperBound)
    }

    @Test("改目标后沿用成本，重新等收敛")
    func targetChanged() {
        var estimator = FrameCostEstimator()
        estimator.observe(actual: 10, target: 10, captureFPS: 60, isAtFloor: false)
        estimator.targetChanged()
        #expect(!estimator.isConverged)
        #expect(estimator.cost == FrameCostEstimator.initialCost)
    }

    @Test("几秒里一帧都没画完时调高，不当成没有数据")
    func noFrames() {
        var estimator = FrameCostEstimator()
        // observe 会修改自身，不能直接写在 #expect 里。
        let isSettled = estimator.observe(actual: 0, target: 10, captureFPS: 60, isAtFloor: false)
        #expect(!isSettled)
        #expect(estimator.cost == FrameCostEstimator.initialCost * 2)
    }
}

/// 校准的过程：什么时候测、哪些测量可信。
struct FrameCalibratorTests {
    /// 每 0.5 秒推进一次。`rendered` 是每秒画出的帧数，`received` 是每秒收到的帧数，`cycle` 是每周期运行多少毫秒。
    private func run(_ calibrator: inout FrameCalibrator, from start: Double, seconds: Double, rendered: Double,
                     received: Double = 60, cycle: Double = 2) {
        for step in 0...Int(seconds * 2) {
            let elapsed = Double(step) / 2
            // 累计值从调用的起点算起，再次调用时变小，相当于流重建。
            let counts = FrameCounts(received: Int(received * elapsed), rendered: Int(rendered * elapsed))
            calibrator.advance(FrameCalibrator.Reading(counts: counts, holds: 0, run: cycle, captureFPS: 60),
                               target: 10, isAtFloor: false, now: start + elapsed)
        }
    }

    @Test("达标后提前结束本轮，一分钟后再测一轮")
    func rounds() {
        var calibrator = FrameCalibrator(now: 0)
        #expect(calibrator.captureFPS(now: 0) == 60)
        run(&calibrator, from: 0, seconds: 3.5, rendered: 10)
        #expect(calibrator.estimator.isConverged)
        #expect(calibrator.captureFPS(now: 3.5) == nil)
        // 间隔期内不提高捕获帧率，到点后重新开始。
        run(&calibrator, from: 60, seconds: 3, rendered: 10)
        #expect(!calibrator.isMeasuring(now: 63))
        run(&calibrator, from: 63.5, seconds: 0, rendered: 10)
        #expect(calibrator.isMeasuring(now: 63.5))
    }

    @Test("放行后重新受限时立即开始新的一轮")
    func resumed() {
        var calibrator = FrameCalibrator(now: 0)
        run(&calibrator, from: 0, seconds: 3.5, rendered: 10)
        calibrator.interrupt()
        #expect(!calibrator.isMeasuring(now: 5))
        run(&calibrator, from: 5, seconds: 0, rendered: 10)
        #expect(calibrator.isMeasuring(now: 5))
    }

    @Test("放行期间全速画出的帧不算进测量")
    func interrupted() {
        /// 读数：累计画出的帧数随参数变，其余相同。
        func reading(_ rendered: Int) -> FrameCalibrator.Reading {
            FrameCalibrator.Reading(counts: FrameCounts(received: rendered * 2, rendered: rendered), holds: 0, run: 2,
                                    captureFPS: 60)
        }
        var calibrator = FrameCalibrator(now: 0)
        calibrator.advance(reading(0), target: 10, isAtFloor: false, now: 0)
        calibrator.interrupt()
        // 没有作废时，这里会算出每秒 100 帧，把成本调低。
        calibrator.advance(reading(400), target: 10, isAtFloor: false, now: 4)
        #expect(calibrator.estimator.cost == FrameCostEstimator.initialCost)
    }

    @Test("一直不达标时，本轮到期也结束")
    func roundExpires() {
        var calibrator = FrameCalibrator(now: 0)
        run(&calibrator, from: 0, seconds: 30, rendered: 1)
        #expect(!calibrator.isMeasuring(now: 30))
        #expect(calibrator.estimator.cost == FrameCostEstimator.costRange.upperBound)
    }

    @Test("流停了或时断时续、画面静止时忽略；运行时间太短而画不完时调高")
    func noFrames() {
        // 流停了；每秒只收到 5 帧。
        for received in [0.0, 5] {
            var stalled = FrameCalibrator(now: 0)
            run(&stalled, from: 0, seconds: 12, rendered: 0, received: received, cycle: 0.5)
            #expect(stalled.estimator.cost == FrameCostEstimator.initialCost)
        }
        // 每周期运行 2 毫秒却没有变化：画面静止。
        var still = FrameCalibrator(now: 0)
        run(&still, from: 0, seconds: 12, rendered: 0)
        #expect(still.estimator.cost == FrameCostEstimator.initialCost)
        var starved = FrameCalibrator(now: 0)
        run(&starved, from: 0, seconds: 3.5, rendered: 0, cycle: 0.5)
        #expect(starved.estimator.cost == FrameCostEstimator.initialCost * 2)
    }

    @Test("中途放行过、运行时间或捕获帧率变了、计数重来的测量作废")
    func dirtyWindows() {
        let begun = FrameCalibrator.Reading(counts: FrameCounts(received: 100, rendered: 50), holds: 0, run: 1, captureFPS: 60)
        var held = begun, longer = begun, slower = begun, restarted = begun, clean = begun
        held.holds = 1
        longer.run = 2
        slower.captureFPS = 15
        restarted.counts = FrameCounts(received: 5, rendered: 2)
        clean.counts = FrameCounts(received: 280, rendered: 53)
        for later in [held, longer, slower, restarted] { #expect(!later.continues(begun)) }
        #expect(clean.continues(begun))
        // 作废后重新起算，成本不变。
        var calibrator = FrameCalibrator(now: 0)
        calibrator.advance(begun, target: 10, isAtFloor: false, now: 0)
        calibrator.advance(held, target: 10, isAtFloor: false, now: 4)
        #expect(calibrator.estimator.cost == FrameCostEstimator.initialCost)
    }
}

/// 帧数的计量（只有 macOS，不在共用用例里）与历史。
struct LoadFramesTests {
    @Test("由画面数求帧率；计数重来或没有捕获流时读不到")
    func frames() {
        let counters: [Int32: LoadCounters] = [1: LoadCounters(cpuSeconds: 0, gpuSeconds: nil, memoryBytes: 1)]
        var meter = LoadMeter()
        #expect(meter.sample(counters: counters, frames: [1: 100], now: 0).isEmpty)
        #expect(meter.sample(counters: counters, frames: [1: 130], now: 2)[1]?.fps == 15)
        #expect(meter.sample(counters: counters, frames: [1: 5], now: 3)[1]?.fps == nil)
        #expect(meter.sample(counters: counters, frames: [:], now: 4)[1]?.fps == nil)
    }

    @Test("历史只保留两分钟")
    func history() {
        var history = LoadHistory()
        for second in 0...200 { history.append(LoadPoint(at: Double(second), cpu: 1, gpu: nil, isLimited: false)) }
        #expect(history.points.first?.at == 80)
        #expect(history.points.count == 121)
    }
}

/// 配置的读写与夹取。
struct FramePacingSettingsTests {
    @Test("没有设置过时不写进配置")
    func absent() throws {
        let data = try JSONEncoder().encode(GeneralSettings())
        #expect(!String(decoding: data, as: UTF8.self).contains("framePacing"))
    }

    @Test("缺失的键取默认值，写出后读回相同")
    func codable() throws {
        let partial = try JSONDecoder().decode(FramePacingSettings.self, from: Data(#"{"enabled": true}"#.utf8))
        #expect(partial == FramePacingSettings(enabled: true))
        var general = GeneralSettings()
        general.framePacing = FramePacingSettings(enabled: true, backgroundFPS: 15, displayHz: 60)
        let decoded = try JSONDecoder().decode(GeneralSettings.self, from: JSONEncoder().encode(general))
        #expect(decoded.framePacing == general.framePacing)
    }

    @Test("超出范围的值被夹回")
    func clamped() {
        var config = AppConfig.makeDefault()
        config.general.framePacing = FramePacingSettings(enabled: true, backgroundFPS: 1, displayHz: -5)
        let result = ConfigValidator.normalized(config)
        #expect(result.config.general.framePacing == FramePacingSettings(enabled: true, backgroundFPS: 5, displayHz: 0))
    }
}
