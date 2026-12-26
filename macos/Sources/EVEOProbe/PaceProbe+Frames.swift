// SPDX-License-Identifier: GPL-3.0-or-later
//
// 探针的 pace frames、sweep、auto：在真实客户端上数画出的帧数，并核对校准（docs/design-fps-limit.md 4.2 节）。
// sweep 与 auto 会限制指定的客户端。限帧器有守护进程与租期，探针被强制结束时客户端会自动恢复。

import EVEOPreviewCore
import EVEOPreviewPlatform
import Foundation

/// 同时捕获几个客户端，每次读取给出上次以来每秒的帧数与占用。
@MainActor private final class ClientMeter {
    /// 一个客户端一段时间内的平均值。
    struct Row {
        /// 每秒收到的帧数。
        var received: Double
        /// 每秒画出的帧数。
        var rendered: Double
        /// 占用。
        var load: LoadSample
    }

    /// 被测的客户端。
    let clients: [WindowInfo]
    /// 数帧用的捕获服务。
    let service = SCKCaptureService()
    private let sampler = ProcessLoadSampler()
    private var meter = LoadMeter()
    private var previous: [Int32: FrameCounts] = [:]
    private var lastAt = 0.0

    /// 选出客户端并开始捕获。`pids` 为空时测全部。
    init(pids: [Int32] = []) async {
        let all = ClientWindowSelector.mainWindows(from: await Probe.windows.candidateWindows())
        clients = pids.isEmpty ? all : all.filter { pids.contains($0.pid) }
        service.countsRenderedFrames = true
        // 与缩略图相近的尺寸；帧率用「帧率与负载」页可见时的 60。
        let specs = clients.reduce(into: [WindowID: CaptureSpec]()) { result, window in
            result[window.windowID] = CaptureProbe.makeSpec(window: window, scale: 2, args: ["--width", "640", "--fps", "60"])
        }
        service.reconcile(specs, liveWindows: Set(specs.keys))
    }

    /// 某个客户端累计的帧数。
    func counts(_ pid: Int32) -> FrameCounts? {
        clients.first { $0.pid == pid }.flatMap { service.frameCounts(for: $0.windowID) }
    }

    /// 上次读取以来的平均值；第一次只建基线，返回空。
    func read() async -> [Int32: Row] {
        let load = meter.sample(counters: await sampler.counters(for: clients.map(\.pid)), frames: [:], now: PaceProbe.now)
        let elapsed = PaceProbe.now - lastAt
        lastAt = PaceProbe.now
        var rows: [Int32: Row] = [:]
        for client in clients {
            guard let counts = counts(client.pid) else { continue }
            defer { previous[client.pid] = counts }
            guard let last = previous[client.pid], let sample = load[client.pid] else { continue }
            rows[client.pid] = Row(received: Double(counts.received - last.received) / elapsed,
                                   rendered: Double(counts.rendered - last.rendered) / elapsed, load: sample)
        }
        return rows
    }

    /// 一行的文字。
    static func text(_ row: Row) -> String {
        String(format: "收到 %.1f  画出 %.1f  CPU %.1f%%  GPU %.1f%%", row.received, row.rendered, row.load.cpu,
               row.load.gpu ?? -1)
    }
}

extension PaceProbe {
    /// 单调时钟的秒数。
    static var now: Double { ProcessInfo.processInfo.systemUptime }

    /// 每秒打印全部客户端收到与画出的帧数和占用，用来核对数出来的帧数是否可信。
    static func frames(seconds: Int) async -> Int32 {
        let meter = await ClientMeter()
        guard !meter.clients.isEmpty else {
            print("没有 EVE 客户端")
            return 1
        }
        for second in 0...max(seconds, 1) {
            let front = Probe.workspace.frontmost(among: meter.clients.map(\.pid))
            for (pid, row) in await meter.read().sorted(by: { $0.key < $1.key }) {
                print("第 \(second) 秒 PID \(pid)\(front == .client(pid: pid) ? "（前台）" : "")  \(ClientMeter.text(row))")
            }
            try? await Task.sleep(for: .seconds(1))
        }
        await meter.service.stopAll()
        return 0
    }

    /// 依次用几档运行时间限制一个客户端。每档先等 1 秒再开始计。
    static func sweep(_ arguments: [String]) async -> Int32 {
        guard arguments.count == 3, let pid = Int32(arguments[0]), let seconds = Double(arguments[2]) else {
            return Probe.usage()
        }
        let runs = arguments[1].split(separator: ",").compactMap { Double($0) }
        let meter = await ClientMeter(pids: [pid])
        guard !meter.clients.isEmpty, !runs.isEmpty else { return Probe.usage() }
        let pacer = ProcessPacer()
        for run in runs {
            guard pacer.apply(run > 0 ? [pid: run] : [:]) else {
                print("限帧器起不来")
                return 1
            }
            await hold(pacer, seconds: 1)
            _ = await meter.read()
            await hold(pacer, seconds: seconds)
            guard let row = await meter.read()[pid] else { continue }
            // 每帧成本 = 每秒运行的毫秒数 ÷ 画出的帧数，用来定初值与上限。
            let cost = run / PulseMath.periodMilliseconds * 1000 / max(row.rendered, 0.01)
            print(String(format: "每周期 %.2f 毫秒  每帧成本 %.1f 毫秒  %@", run, run > 0 ? cost : 0, ClientMeter.text(row)))
            fflush(stdout)
        }
        pacer.releaseAll()
        await meter.service.stopAll()
        return 0
    }

    /// 用应用里的校准逻辑限制几个客户端，看能否稳定在目标帧数上。
    static func auto(_ arguments: [String]) async -> Int32 {
        guard arguments.count >= 3, let target = Int(arguments[0]), let seconds = Double(arguments[1]) else {
            return Probe.usage()
        }
        let meter = await ClientMeter(pids: arguments.dropFirst(2).compactMap { Int32($0) })
        guard !meter.clients.isEmpty else { return Probe.usage() }
        let pacer = ProcessPacer()
        var calibrators = Dictionary(uniqueKeysWithValues: meter.clients.map { ($0.pid, FrameCalibrator(now: now)) })
        let begun = now
        var step = 0
        while now - begun < seconds {
            let plans = calibrators.compactMapValues { PulseMath.plan(fps: target, costMilliseconds: $0.estimator.cost) }
            guard pacer.apply(plans.mapValues(\.runMilliseconds)) else {
                print("限帧器起不来")
                return 1
            }
            await hold(pacer, seconds: 0.5)
            for (pid, plan) in plans {
                let reading = meter.counts(pid).map {
                    FrameCalibrator.Reading(counts: $0, holds: pacer.holdCount(pid), run: plan.runMilliseconds, captureFPS: 60)
                }
                calibrators[pid]?.advance(reading, target: target, isAtFloor: plan.isAtFloor, now: now)
            }
            step += 1
            // 每秒打印一次：每 0.5 秒推进两步。
            guard step.isMultiple(of: 2) else { continue }
            for (pid, row) in await meter.read().sorted(by: { $0.key < $1.key }) {
                let estimator = calibrators[pid]?.estimator
                print(String(format: "第 %.0f 秒 PID %d  成本 %.1f %@  %@", now - begun, pid, estimator?.cost ?? 0,
                             estimator?.isConverged == true ? "已校准" : "校准中", ClientMeter.text(row)))
            }
            fflush(stdout)
        }
        pacer.releaseAll()
        await meter.service.stopAll()
        return 0
    }

    /// 保持限帧若干秒，期间每 0.5 秒续期。
    private static func hold(_ pacer: ProcessPacer, seconds: Double) async {
        let end = now + seconds
        while now < end {
            pacer.renewLease()
            try? await Task.sleep(for: .seconds(min(0.5, max(end - now, 0.01))))
        }
    }
}
