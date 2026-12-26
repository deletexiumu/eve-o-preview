// SPDX-License-Identifier: GPL-3.0-or-later
//
// 探针的 pace 命令：在真实系统上验证限帧器、守护进程与负载读取（docs/design-fps-limit.md 第 7 节）。
//
//   pace test                      对两个自己起的 `yes` 子进程限速，核对 CPU 占比，再核对放行后恢复。不碰 EVE。
//   pace hold <pid> <毫秒> <秒数>   对指定进程限速若干秒。用来测试探针被强制结束或挂起时，对方能否恢复运行。
//   pace load [秒数]               每秒打印全部 EVE 客户端的 CPU、GPU 与内存。只读，不限速。
//   pace frames [秒数]             捕获全部 EVE 客户端，每秒打印收到的帧数与内容有变化的帧数。只读，不限速，不存画面。

import Darwin
import EVEOPreviewCore
import EVEOPreviewPlatform
import Foundation

/// pace 命令。
@MainActor enum PaceProbe {
    /// 分派子命令，返回退出码。
    static func run(_ arguments: [String]) async -> Int32 {
        let rest = Array(arguments.dropFirst())
        switch arguments.first {
        case "test": return await test()
        case "hold": return await hold(rest)
        case "frames": return await frames(seconds: rest.first.flatMap(Int.init) ?? 5)
        case "load": return await load(seconds: rest.first.flatMap(Int.init) ?? 5)
        default: return Probe.usage()
        }
    }

    /// 限速的准确度：占空比与 CPU 占比应当一致，放行后回到全速。
    private static func test() async -> Int32 {
        // yes 占满一个核心，是最简单的「全速运行的进程」。
        let children = (0..<2).compactMap { _ in burn() }
        defer { children.forEach { $0.terminate() } }
        guard children.count == 2 else {
            print("起不了测试子进程")
            return 1
        }
        let pids = children.map(\.processIdentifier)
        let pacer = ProcessPacer()
        var passed = true
        /// 限速 4 秒，核对每个子进程的 CPU 占比。
        func check(_ name: String, _ runs: [Int32: Double], expected: [Double], tolerance: Double) async {
            guard pacer.apply(runs) else {
                print("\(name)：限帧器起不来")
                passed = false
                return
            }
            let usage = await measure(pids, seconds: 4, pacer: pacer)
            for (index, pid) in pids.enumerated() {
                let actual = usage[pid] ?? -1
                let isGood = abs(actual - expected[index]) <= tolerance
                passed = passed && isGood
                print(String(format: "%@ 子进程 %d：CPU %.1f%%，期望 %.1f%% ± %.0f  %@", name, index + 1, actual,
                             expected[index], tolerance, isGood ? "通过" : "不符"))
            }
        }
        let period = PulseMath.periodMilliseconds
        await check("不限", [:], expected: [100, 100], tolerance: 10)
        await check("限速", [pids[0]: 0.54, pids[1]: 3], expected: [0.54 / period * 100, 3 / period * 100], tolerance: 4)
        pacer.releaseAll()
        await check("放行", [:], expected: [100, 100], tolerance: 10)
        // 不续期：2 秒的租期过后自动放行，6 秒里大约有 4 秒是全速。
        _ = pacer.apply([pids[0]: 0.54])
        let expired = await measure([pids[0]], seconds: 6, pacer: nil)[pids[0]] ?? 0
        let isReleased = expired > 50
        passed = passed && isReleased
        print(String(format: "主线程不续期：6 秒平均 CPU %.1f%%，应当超过 50%%  %@", expired, isReleased ? "通过" : "不符"))
        pacer.releaseAll()
        print(passed ? "全部通过" : "有不符的项")
        return passed ? 0 : 1
    }

    /// 起一个占满一个核心的子进程。
    private static func burn() -> Process? {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/yes")
        process.standardOutput = FileHandle.nullDevice
        return (try? process.run()).map { process }
    }

    /// 量若干秒内的 CPU 占比；给了限帧器时每 0.5 秒续期。
    private static func measure(_ pids: [Int32], seconds: Double, pacer: ProcessPacer?) async -> [Int32: Double] {
        let sampler = ProcessLoadSampler()
        var meter = LoadMeter()
        let uptime = { ProcessInfo.processInfo.systemUptime }
        // 先等半秒，跳过切换瞬间。
        pacer?.renewLease()
        try? await Task.sleep(for: .seconds(0.5))
        _ = meter.sample(counters: await sampler.counters(for: pids), frames: [:], now: uptime())
        let end = uptime() + seconds
        while uptime() < end {
            pacer?.renewLease()
            try? await Task.sleep(for: .seconds(0.5))
        }
        return meter.sample(counters: await sampler.counters(for: pids), frames: [:], now: uptime()).mapValues(\.cpu)
    }

    /// 对指定进程限速若干秒。
    private static func hold(_ arguments: [String]) async -> Int32 {
        guard arguments.count == 3, let pid = Int32(arguments[0]), let run = Double(arguments[1]),
              let seconds = Double(arguments[2]) else { return Probe.usage() }
        let pacer = ProcessPacer()
        guard pacer.apply([pid: run]) else {
            print("限帧器起不来")
            return 1
        }
        print("正在限速 PID \(pid)，本进程 \(getpid())")
        fflush(stdout)
        let end = ProcessInfo.processInfo.systemUptime + seconds
        while ProcessInfo.processInfo.systemUptime < end {
            pacer.renewLease()
            try? await Task.sleep(for: .seconds(0.5))
        }
        pacer.releaseAll()
        return 0
    }

    /// 每秒打印全部客户端的占用。
    private static func load(seconds: Int) async -> Int32 {
        let clients = ClientWindowSelector.mainWindows(from: await Probe.windows.candidateWindows())
        guard !clients.isEmpty else {
            print("没有 EVE 客户端")
            return 1
        }
        let sampler = ProcessLoadSampler()
        var meter = LoadMeter()
        for _ in 0...max(seconds, 1) {
            let counters = await sampler.counters(for: clients.map(\.pid))
            let samples = meter.sample(counters: counters, frames: [:], now: ProcessInfo.processInfo.systemUptime)
            for (pid, sample) in samples.sorted(by: { $0.key < $1.key }) {
                let gpu = sample.gpu.map { String(format: "%.1f%%", $0) } ?? "读不到"
                print(String(format: "PID %d  CPU %.1f%%  GPU %@  内存 %.2f GB  已运行 %.0f 秒", pid, sample.cpu, gpu,
                             Double(sample.memoryBytes) / 1_073_741_824, sampler.age(of: pid) ?? -1))
            }
            try? await Task.sleep(for: .seconds(1))
        }
        return 0
    }

    /// 每秒打印全部客户端收到的帧数、内容有变化的帧数与占用，用来核对数出来的帧数是否可信。
    private static func frames(seconds: Int) async -> Int32 {
        let clients = ClientWindowSelector.mainWindows(from: await Probe.windows.candidateWindows())
        guard !clients.isEmpty else {
            print("没有 EVE 客户端")
            return 1
        }
        let service = SCKCaptureService()
        service.countsRenderedFrames = true
        // 与缩略图相近的尺寸；帧率用本页可见时的 60。
        let specs = clients.reduce(into: [WindowID: CaptureSpec]()) { result, window in
            result[window.windowID] = CaptureProbe.makeSpec(window: window, scale: 2, args: ["--width", "640", "--fps", "60"])
        }
        service.reconcile(specs, liveWindows: Set(specs.keys))
        let sampler = ProcessLoadSampler()
        var meter = LoadMeter()
        var previous: [WindowID: CaptureStatistics] = [:]
        for second in 0...max(seconds, 1) {
            let load = meter.sample(counters: await sampler.counters(for: clients.map(\.pid)), frames: [:],
                                    now: ProcessInfo.processInfo.systemUptime)
            let front = Probe.workspace.frontmost(among: clients.map(\.pid))
            for client in clients {
                let stats = service.statistics(for: client.windowID) ?? CaptureStatistics()
                let last = previous[client.windowID] ?? CaptureStatistics()
                previous[client.windowID] = stats
                guard second > 0, let sample = load[client.pid] else { continue }
                print(String(format: "第 %d 秒 PID %d%@  收到 %d  有变化 %d  CPU %.1f%%  GPU %.1f%%", second, client.pid,
                             front == .client(pid: client.pid) ? "（前台）" : "", stats.complete - last.complete, stats.changed - last.changed,
                             sample.cpu, sample.gpu ?? -1))
            }
            try? await Task.sleep(for: .seconds(1))
        }
        await service.stopAll()
        return 0
    }
}
