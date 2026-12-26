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

    @Test("成本估高或估低时几个窗口内收敛", arguments: [3.5, 5, 6, 9, 14, 20])
    func converges(trueCost: Double) throws {
        let result = try #require(converge(trueCost: trueCost, fps: 20))
        #expect(abs(result.cost - trueCost) / trueCost < 0.12)
        #expect(result.windows <= 4)
    }

    @Test("成本被误调到上限后，高目标帧数下也能降回来")
    func recoversFromUpperBound() throws {
        var estimator = FrameCostEstimator()
        // 画面静止：数到的帧数一直很少，成本涨到上限。
        for _ in 0..<50 { estimator.observe(actual: 0.5, target: 40, captureFPS: 60, isAtFloor: false) }
        #expect(estimator.cost == FrameCostEstimator.costRange.upperBound)
        // 画面动起来后按真实成本 6 毫秒出帧，捕获流最多数到 60。
        for _ in 0..<20 {
            let plan = try #require(PulseMath.plan(fps: 40, costMilliseconds: estimator.cost))
            let actual = min(plan.runMilliseconds / PulseMath.periodMilliseconds * 1000 / 6, 60)
            estimator.observe(actual: actual, target: 40, captureFPS: 60, isAtFloor: plan.isAtFloor)
        }
        #expect(abs(estimator.cost - 6) / 6 < 0.12)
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
        #expect(estimator.cost == 6)
        estimator.observe(actual: 5, target: 10, captureFPS: 60, isAtFloor: false)
        #expect(abs(estimator.cost - 7.5) < 0.0001)
    }

    @Test("画面静止、捕获流数不到目标帧数时不会一路调高")
    func unmeasurable() {
        var estimator = FrameCostEstimator()
        // 没有新画面：忽略。
        estimator.observe(actual: 0, target: 10, captureFPS: 60, isAtFloor: false)
        // 目标 14 超过捕获帧率 15 的八成：偏低不可信。
        estimator.observe(actual: 8, target: 14, captureFPS: 15, isAtFloor: false)
        #expect(estimator.cost == 6)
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
        #expect(estimator.cost == 6)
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
