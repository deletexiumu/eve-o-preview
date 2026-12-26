// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「帧率与负载」页可见时的采样，与「限制前后对比」（docs/design-fps-limit.md 第 3 节）。
// 页面关着时不采样，没有开销。

import EVEOPreviewCore
import Foundation

extension FrameLimitController {
    /// 采样的间隔，单位秒。
    static let sampleInterval = 1.0

    /// 页面变为可见或不可见。离开页面时进行中的对比作废。
    func setMonitoring(_ isOn: Bool) {
        guard isOn != (monitorTask != nil) else { return }
        if isOn {
            meter = LoadMeter()
            history = LoadHistory()
            samples = [:]
            availableRates = services.display.availableRates()
            monitorTask = Task { [weak self] in
                while !Task.isCancelled {
                    await self?.sampleOnce()
                    try? await Task.sleep(for: .seconds(Self.sampleInterval))
                }
            }
        } else {
            monitorTask?.cancel()
            monitorTask = nil
            if comparison != nil { finishComparison(.aborted(.cancelled)) }
        }
        onActivityChange?()
        onCaptureChange?()
    }

    /// 接入或拔掉了显示器：能选的刷新率可能变了。
    func screensChanged() {
        if monitorTask != nil { availableRates = services.display.availableRates() }
        replan()
    }

    /// 读一次全部客户端的累计值，算出占用，推进对比。
    private func sampleOnce() async {
        let counters = await services.load.counters(for: context.clients.map(\.pid))
        // 读取是异步的，期间可能离开了页面。
        guard monitorTask != nil, !Task.isCancelled else { return }
        var frames: [Int32: Int] = [:]
        for client in context.clients { frames[client.pid] = frameCounts(client.id)?.rendered }
        let now = now
        let fresh = meter.sample(counters: counters, frames: frames, now: now)
        samples = fresh
        if !fresh.isEmpty {
            let total = LoadSample.total(fresh.values)
            history.append(LoadPoint(at: now, cpu: total.cpu, gpu: total.gpu, isLimited: !limited.isEmpty))
        }
        advanceComparison(samples: fresh, now: now)
    }

    // MARK: - 对比

    /// 开始对比。功能开关关着时也可以，用的是当前填的帧率。
    func startComparison() {
        guard comparison == nil, monitorTask != nil, canCompare else { return }
        retryAfterFailure()
        outcome = nil
        abortReason = nil
        comparisonFraction = 0
        comparison = LoadComparison(now: now, clients: Set(context.clients.map(\.pid)), active: activePID)
        replan()
    }

    /// 用户取消对比。
    func cancelComparison() {
        guard comparison != nil else { return }
        finishComparison(.aborted(.cancelled))
    }

    /// 每次采样后推进一步。阶段换了时重新规划，让限制随之生效或取消。
    private func advanceComparison(samples: [Int32: LoadSample], now: Double) {
        guard var running = comparison else { return }
        // 守护进程不可用时不会好转，不必等到超时。
        guard isApplied else { return finishComparison(.aborted(.notApplied)) }
        let previous = running.phase
        let progress = running.advance(LoadComparison.Tick(
            now: now, clients: Set(context.clients.map(\.pid)), active: activePID,
            isApplied: isApplied, isConverged: isConverged, samples: samples))
        guard progress == .running else { return finishComparison(progress) }
        comparison = running
        comparisonFraction = running.fraction(now: now)
        if running.phase != previous { replan() }
    }

    /// 结束对比，记下结果或原因，限帧回到开关决定的状态。
    private func finishComparison(_ progress: LoadComparison.Progress) {
        comparison = nil
        switch progress {
        case .finished(let result): outcome = result
        case .aborted(let reason): abortReason = reason
        case .running: break
        }
        replan()
    }
}
