// SPDX-License-Identifier: GPL-3.0-or-later
//
// 演示模式的「帧率与负载」服务：只记下名单，不发任何信号、不改显示器；占用是按名单编出来的数字，
// 用来在没有 EVE 客户端的机器上查看页面、走一遍对比。

import EVEOPreviewCore
import EVEOPreviewPlatform
import Foundation
import os

/// 组装演示模式的三个服务。
@MainActor
enum FakeFrameLimitServices {
    /// 三个服务共用同一份「受限名单」，负载随它变化。
    static func make() -> FrameLimitServices {
        let limited = OSAllocatedUnfairLock(initialState: Set<Int32>())
        return FrameLimitServices(pacer: FakePacer(limited: limited), display: FakeDisplayRate(),
                                  load: FakeLoadSampler(limited: limited))
    }
}

/// 假的限帧器：假客户端的 PID 不对应真实进程，这里绝不发信号。
@MainActor
private final class FakePacer: ProcessPacing {
    var onFailure: (@MainActor () -> Void)?
    /// 与假负载共用的受限名单。
    private let limited: OSAllocatedUnfairLock<Set<Int32>>

    init(limited: OSAllocatedUnfairLock<Set<Int32>>) {
        self.limited = limited
    }

    func apply(_ runs: [Int32: Double]) -> Bool {
        let pids = Set(runs.keys)
        limited.withLock { $0 = pids }
        return true
    }

    func renewLease() {}
    func holdCount(_ pid: Int32) -> Int { 0 }
    func releaseAll() { limited.withLock { $0 = [] } }
    func recover(_ pid: Int32) {}
}

/// 假的刷新率控制：给出几个常见的值，选了也不改显示器。
@MainActor
private final class FakeDisplayRate: DisplayRateControlling {
    func availableRates() -> [Int] { [120, 100, 60, 50] }
    func apply(hz: Int, windows: [ScreenRect]) {}
    func systemDidWake() {}
}

/// 假的负载：每个客户端按固定的占用累加，受限的低一些，另加一点随时间的起伏。
private actor FakeLoadSampler: LoadSampling {
    /// 与假限帧器共用的受限名单。
    private let limited: OSAllocatedUnfairLock<Set<Int32>>
    /// 累计值。
    private var totals: [Int32: LoadCounters] = [:]
    /// 上次累加的时刻。
    private var last = ProcessInfo.processInfo.systemUptime

    init(limited: OSAllocatedUnfairLock<Set<Int32>>) {
        self.limited = limited
    }

    func counters(for pids: [Int32]) async -> [Int32: LoadCounters] {
        let now = ProcessInfo.processInfo.systemUptime
        let elapsed = now - last
        last = now
        let slow = limited.withLock { $0 }
        for pid in pids {
            let wave = 1 + 0.08 * sin(now / 3 + Double(pid % 7))
            let cpu = (slow.contains(pid) ? 0.15 : 0.49) * wave
            let gpu = (slow.contains(pid) ? 0.02 : 0.2) * wave
            var total = totals[pid] ?? LoadCounters(cpuSeconds: 0, gpuSeconds: 0, memoryBytes: 0, age: 3600)
            total.cpuSeconds += cpu * elapsed
            total.gpuSeconds = (total.gpuSeconds ?? 0) + gpu * elapsed
            total.memoryBytes = 2_400_000_000 + UInt64(pid % 7) * 90_000_000
            totals[pid] = total
        }
        return totals.filter { pids.contains($0.key) }
    }

    nonisolated func age(of pid: Int32) -> Double? { 3600 }
}
