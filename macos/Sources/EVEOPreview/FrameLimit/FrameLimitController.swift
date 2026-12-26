// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「帧率与负载」的总控（docs/design-fps-limit.md 第 3、4 节）：决定此刻限哪些客户端，校准每帧成本，
// 控制显示器刷新率。协调器在客户端、前台、悬停或配置变化时调用 `update`，设置页直接读这里的状态。
//
// 本文件是限帧；页面可见时的采样与「限制前后对比」在 FrameLimitController+Monitor.swift。
// 规则都在 Core（PacingPlanner、PulseMath、FrameCostEstimator），发信号与改显示模式都在平台层。

import EVEOPreviewCore
import EVEOPreviewPlatform
import Foundation
import Observation

/// 限帧与负载的总控。全部方法在主线程调用。
@MainActor
@Observable
final class FrameLimitController {
    /// 协调器每次交来的现状。
    struct Context: Equatable {
        /// 在线客户端。
        var clients: [EVEClient] = []
        /// 当前前台。
        var frontmost: FrontmostContext = .other
        /// 鼠标正悬停在哪个客户端的缩略图上。
        var hoveredPID: Int32?
        /// 限帧设置。
        var settings = FramePacingSettings()
    }

    /// 设置页状态行的内容。
    enum Status: Equatable {
        /// 开关关着，也没有在对比。
        case off
        /// 没有客户端在线。
        case noClients
        /// 有客户端，但都不需要限。
        case nothingToLimit
        /// 正在限制。
        case limiting
        /// 守护进程不可用，没有限制。
        case failed
    }

    /// 一段正在进行的校准测量。
    private struct Calibration {
        /// 开始时刻。
        var startedAt: Double
        /// 开始时捕获流累计的画面数。
        var frames: Int
        /// 开始时累计的临时放行次数；变了说明中途全速跑过，这一段作废。
        var holds: Int
        /// 每个周期运行多久；中途变了也作废。
        var run: Double
    }

    /// 校准测量一段多久，单位秒。
    static let calibrationSeconds = 3.0
    /// 开始限帧或改目标后，最多多久内临时提高捕获帧率。
    static let calibrationLimit = 15.0
    /// 续期与校准的间隔，单位秒。限帧器的租期是 2 秒，这里留足余量。
    static let tickInterval = 0.5

    // MARK: 设置页读的状态

    /// 状态行。
    private(set) var status: Status = .off
    /// 正在受限的客户端。
    private(set) var limited: Set<Int32> = []
    /// 有客户端已经降到下限。
    private(set) var isAtFloor = false
    /// 最近一秒每个客户端的占用；页面可见时才更新。
    var samples: [Int32: LoadSample] = [:]
    /// 最近两分钟的合计。
    var history = LoadHistory()
    /// 能选的刷新率；页面打开时读一次。
    var availableRates: [Int] = []
    /// 正在进行的对比。
    var comparison: LoadComparison?
    /// 对比的进度（0～1）。
    var comparisonFraction = 0.0
    /// 最近一次对比的结果。
    var outcome: LoadComparison.Outcome?
    /// 最近一次对比中止的原因。
    var abortReason: LoadComparison.AbortReason?

    // MARK: 内部状态

    /// 平台服务。
    @ObservationIgnored let services: FrameLimitServices
    /// 某个窗口的捕获流累计交出的画面数。
    @ObservationIgnored let completedFrames: (WindowID) -> Int?
    /// 是否在限帧或采样变了：协调器据此声明或结束后台活动。
    @ObservationIgnored var onActivityChange: (() -> Void)?
    /// 捕获帧率的要求变了：协调器据此重算。
    @ObservationIgnored var onCaptureChange: (() -> Void)?
    /// 页面可见时的采样循环。
    @ObservationIgnored var monitorTask: Task<Void, Never>?
    /// 由累计值求占用。
    @ObservationIgnored var meter = LoadMeter()
    /// 最近一次交来的现状。
    @ObservationIgnored private(set) var context = Context()
    /// 最近一个在前台的客户端。
    @ObservationIgnored private var lastActivePID: Int32?
    /// 临时放行的客户端与到期时刻。
    @ObservationIgnored private var grants: [Int32: Double] = [:]
    /// 见过的客户端，用来给新出现的补发一次「继续」。
    @ObservationIgnored private var known: Set<Int32> = []
    /// 每个客户端的每帧成本。
    @ObservationIgnored private var estimators: [Int32: FrameCostEstimator] = [:]
    /// 每个受限客户端每周期运行多久。
    @ObservationIgnored private var runs: [Int32: Double] = [:]
    /// 进行中的校准测量。
    @ObservationIgnored private var calibrations: [Int32: Calibration] = [:]
    /// 每个客户端临时提高捕获帧率的截止时刻。
    @ObservationIgnored private var calibrateUntil: [Int32: Double] = [:]
    /// 上次规划交给捕获服务的帧率。
    @ObservationIgnored private var captureRates: [WindowID: Int] = [:]
    /// 守护进程不可用。用户重新拨开关或开始对比时清掉重试。
    @ObservationIgnored private var isFailed = false
    /// 续期与校准的定时器。
    @ObservationIgnored private var timer: Timer?
    /// 应用正在退出：不再限帧。
    @ObservationIgnored private var isStopped = false
    @ObservationIgnored let log = AppLog.logger("FrameLimit")

    /// 用平台服务与读画面数的函数建总控，不立即做事。
    init(services: FrameLimitServices, completedFrames: @escaping (WindowID) -> Int?) {
        self.services = services
        self.completedFrames = completedFrames
        services.pacer.onFailure = { [weak self] in self?.pacerFailed() }
    }

    /// 单调时钟的秒数。
    var now: Double { ProcessInfo.processInfo.systemUptime }

    /// 正在使用的客户端：前台的那个；前台不是客户端时是最近用过的那个。
    var activePID: Int32? {
        if case .client(let pid) = context.frontmost { return pid }
        return lastActivePID
    }

    /// 此刻是否要求限帧：对比期间听对比的，其余时候看开关。
    private var isEnabled: Bool { comparison?.limitOverride ?? context.settings.enabled }

    /// 是否需要防 App Nap：正在限帧或采样时，定时都不能被拖慢。
    var needsBackgroundActivity: Bool { !isStopped && (timer != nil || monitorTask != nil) }

    /// 除了正在用的客户端还有没有别的；没有又没选刷新率时，对比不出东西。
    var canCompare: Bool {
        !context.clients.isEmpty && (context.clients.contains { $0.pid != activePID } || context.settings.displayHz > 0)
    }

    // MARK: - 入口

    /// 现状可能变了：重新决定限哪些客户端。没有变化时开销很小，可以随时调用。
    func update(_ new: Context) {
        guard !isStopped else { return }
        let old = context
        context = new
        if case .client(let pid) = new.frontmost { lastActivePID = pid }
        let pids = Set(new.clients.map(\.pid))
        if let last = lastActivePID, !pids.contains(last) { lastActivePID = nil }
        // 上次本应用被强制结束时客户端可能还停着，第一次见到就补发一次「继续」。
        for pid in pids.subtracting(known) { services.pacer.recover(pid) }
        known = pids
        if new.settings.enabled != old.settings.enabled { isFailed = false }
        if new.settings.backgroundFPS != old.settings.backgroundFPS { targetChanged() }
        replan()
    }

    /// 马上要切换到某个客户端：先放行，让它及时响应激活请求。
    func grant(_ pid: Int32) {
        guard !isStopped, context.settings.enabled || comparison != nil else { return }
        grants[pid] = now + PacingPlanner.activationGrant
        replan()
    }

    /// 在别处按下了鼠标左键。点到露在外面的后台客户端窗口时先放行它，不等前台变化的通知。
    ///
    /// 几个客户端常常叠在同一位置。点在前台客户端的窗口里时，点到的就是它，不放行下面的：
    /// 否则在游戏里每点一下，后台客户端都会全速跑一秒。
    func mousePressed(at point: ScreenPoint) {
        guard !limited.isEmpty else { return }
        if case .client(let pid) = context.frontmost,
           context.clients.contains(where: { $0.pid == pid && $0.windowFrame.contains(point) }) { return }
        for client in context.clients where limited.contains(client.pid) && client.isOnScreen
            && client.windowFrame.contains(point) {
            grant(client.pid)
        }
    }

    /// 系统唤醒：显示模式可能已被系统改回，重新核对。
    func systemDidWake() {
        services.display.systemDidWake()
        replan()
    }

    /// 放行全部客户端并恢复显示器，此后不再限帧。退出的第一步调用，可以重复调用。
    func stop() {
        services.pacer.releaseAll()
        guard !isStopped else { return }
        isStopped = true
        services.display.apply(hz: 0, windows: [])
        timer?.invalidate()
        timer = nil
        monitorTask?.cancel()
        monitorTask = nil
        comparison = nil
        runs = [:]
        limited = []
        status = .off
    }

    /// 开始对比前清掉失败状态，让它重试一次。
    func retryAfterFailure() { isFailed = false }

    // MARK: - 规划

    /// 按现状算出名单与每个客户端的运行时间，交给限帧器与显示器。
    func replan() {
        guard !isStopped else { return }
        let now = now
        grants = grants.filter { $0.value > now }
        let wanted = isEnabled && !isFailed ? plannedRuns(now: now) : [:]
        if wanted != runs {
            // 退出名单或运行时间变了的客户端，进行中的测量作废。
            calibrations = calibrations.filter { wanted[$0.key] == $0.value.run }
            runs = wanted
            if !services.pacer.apply(wanted) { return pacerFailed() }
        }
        services.display.apply(hz: isEnabled ? context.settings.displayHz : 0, windows: context.clients.map(\.windowFrame))
        publish()
        updateTimer()
    }

    /// 要限的客户端与各自每周期的运行时间。
    private func plannedRuns(now: Double) -> [Int32: Double] {
        let clients = context.clients.map { PacingClient(pid: $0.pid, age: services.load.age(of: $0.pid)) }
        let paced = PacingPlanner.pacedPIDs(PacingInput(
            clients: clients, frontmost: context.frontmost, lastActivePID: lastActivePID,
            hoveredPID: context.hoveredPID, grants: grants, now: now))
        estimators = estimators.filter { known.contains($0.key) }
        calibrateUntil = calibrateUntil.filter { known.contains($0.key) }
        var result: [Int32: Double] = [:]
        for pid in paced {
            if estimators[pid] == nil {
                estimators[pid] = FrameCostEstimator()
                calibrateUntil[pid] = now + Self.calibrationLimit
                onCaptureChange?()
            }
            result[pid] = pulse(for: pid)?.runMilliseconds
        }
        return result
    }

    /// 某个客户端当前的脉冲；nil 表示不用暂停。
    private func pulse(for pid: Int32) -> PulsePlan? {
        guard let estimator = estimators[pid] else { return nil }
        return PulseMath.plan(fps: context.settings.backgroundFPS, costMilliseconds: estimator.cost)
    }

    /// 更新设置页读的状态。值没变时不赋值，避免无谓的重绘。
    private func publish() {
        let pids = Set(runs.keys)
        if limited != pids { limited = pids }
        let floor = pids.contains { pulse(for: $0)?.isAtFloor == true }
        if isAtFloor != floor { isAtFloor = floor }
        let next: Status
        if isFailed {
            next = .failed
        } else if !isEnabled {
            next = .off
        } else if context.clients.isEmpty {
            next = .noClients
        } else {
            next = pids.isEmpty ? .nothingToLimit : .limiting
        }
        if status != next { status = next }
    }

    /// 限帧器做不下去：它已经放行了全部客户端，这里记下并停止。
    private func pacerFailed() {
        log.error("限帧停止：守护进程不可用")
        isFailed = true
        runs = [:]
        calibrations = [:]
        publish()
        updateTimer()
    }

    /// 目标帧数变了：成本沿用，重新校准。
    private func targetChanged() {
        for pid in estimators.keys { estimators[pid]?.targetChanged() }
        calibrations = [:]
        restartCalibration()
    }

    /// 重新给每个客户端一段提高捕获帧率的时间。
    private func restartCalibration() {
        let until = now + Self.calibrationLimit
        for pid in estimators.keys { calibrateUntil[pid] = until }
        onCaptureChange?()
    }

    // MARK: - 续期与校准

    /// 要限帧且有客户端时开着定时器：续期、让放行与「刚启动」的豁免按时到期、校准。
    private func updateTimer() {
        let needed = isEnabled && !isFailed && !context.clients.isEmpty
        if needed, timer == nil {
            let timer = Timer(timeInterval: Self.tickInterval, repeats: true) { [weak self] _ in
                MainActor.assumeIsolated { self?.tick() }
            }
            // 用 common 模式：拖动窗口、打开菜单时也要续期，否则 2 秒后会自动放行。
            RunLoop.main.add(timer, forMode: .common)
            self.timer = timer
            onActivityChange?()
        } else if !needed, let running = timer {
            running.invalidate()
            timer = nil
            onActivityChange?()
        }
    }

    /// 每 0.5 秒一次。
    private func tick() {
        services.pacer.renewLease()
        calibrate()
        replan()
    }

    /// 推进每个受限客户端的校准测量。只有整段都干净（没有放行过、运行时间没变、画面计数没有重来）才采用。
    private func calibrate() {
        let now = now
        for client in context.clients {
            let pid = client.pid
            guard let run = runs[pid], client.isMinimized != true, let frames = completedFrames(client.id) else {
                calibrations[pid] = nil
                continue
            }
            let fresh = Calibration(startedAt: now, frames: frames, holds: services.pacer.holdCount(pid), run: run)
            guard let begun = calibrations[pid], begun.holds == fresh.holds, begun.run == run, frames >= begun.frames else {
                calibrations[pid] = fresh
                continue
            }
            let elapsed = now - begun.startedAt
            guard elapsed >= Self.calibrationSeconds else { continue }
            calibrations[pid] = fresh
            let wasConverged = estimators[pid]?.isConverged == true
            estimators[pid]?.observe(actual: Double(frames - begun.frames) / elapsed, target: context.settings.backgroundFPS,
                                     captureFPS: captureRates[client.id] ?? 0,
                                     isAtFloor: pulse(for: pid)?.isAtFloor == true)
            if let estimator = estimators[pid], estimator.isConverged, !wasConverged {
                log.info("PID \(pid) 校准完成：每帧 \(estimator.cost, format: .fixed(precision: 1)) 毫秒")
                // 收敛后不再需要提高捕获帧率。
                onCaptureChange?()
            }
        }
    }

    /// 受限客户端的帧率是否都已校准好；测不到帧数的客户端不等。
    var isConverged: Bool {
        context.clients.allSatisfy { client in
            guard runs[client.pid] != nil, completedFrames(client.id) != nil else { return true }
            return estimators[client.pid]?.isConverged == true
        }
    }

    /// 本阶段要求的限制（或不限）是否已经生效。
    var isApplied: Bool { !isEnabled || !isFailed }

    // MARK: - 捕获帧率

    /// 按需要提高捕获帧率：页面可见时要显示真实帧数，校准期间要数得到目标帧数。
    func adjust(_ captures: [WindowID: CaptureSpec]) -> [WindowID: CaptureSpec] {
        guard monitorTask != nil || !runs.isEmpty else {
            captureRates = [:]
            return captures
        }
        let now = now
        var result = captures
        for client in context.clients {
            guard var spec = result[client.id] else { continue }
            if monitorTask != nil {
                spec.framesPerSecond = 60
            } else if runs[client.pid] != nil, estimators[client.pid]?.isConverged == false,
                      now < calibrateUntil[client.pid] ?? 0 {
                let needed = Int((Double(context.settings.backgroundFPS) * 1.5).rounded(.up))
                spec.framesPerSecond = max(spec.framesPerSecond, min(max(needed, 15), 60))
            }
            result[client.id] = spec
        }
        captureRates = result.mapValues(\.framesPerSecond)
        return result
    }
}
