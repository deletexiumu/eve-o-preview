// SPDX-License-Identifier: GPL-3.0-or-later
//
// 输入法候选框跟随（docs/design-ime-follow.md 第 5 节）的移动部分：在专用线程 EVEOPreview.ImeFollow 上
// 监听输入法进程的窗口，候选框落在显示器左下角时把它移到锚点旁边。
// 放在专用线程上：主线程忙时不耽误移动，输入法卡住时 AX 调用也不会拖住主线程。
//
// 监听两种通知（2026-12-25 用微信输入法 3.0.5 实测）：
// - `AXWindowCreated`：第一次组字时候选框出现。
// - `AXWindowMoved`：很快又开始下一次组字时，输入法重用还没销毁的窗口，不再发「创建」，
//   只把它移回左下角。只监听「创建」的话，连着打字时从第二个词起候选框就不跟随了。
// 自己移动窗口也会引起 `AXWindowMoved`，那时窗口已不在左下角或已在目标位置，不会循环。
//
// 线程约定：`state` 有锁；`observers`、`retryAfter`、`reported` 与移动计数只在移动线程上读写；
// `runLoop` 在 `start()` 返回前写好，之后不变。所以标为 `@unchecked Sendable`。
// 线程体强引用本对象，线程结束前本对象不会释放，AX 回调里的非持有指针一直有效。

import AppKit
import ApplicationServices
import EVEOPreviewCore
import os

/// 在专用线程上移动候选框。`start`、`stop`、`sync` 在主线程调用，其余只在移动线程上运行。
final class ImeCandidateMover: @unchecked Sendable {
    /// 一个正在运行的输入法。
    struct InputMethod: Sendable, Equatable {
        /// 进程 PID。
        var pid: Int32
        /// bundle id，只用于日志。
        var bundleIdentifier: String
    }

    /// AX 消息超时，单位是秒。输入法卡住时一次调用最多等这么久。
    private static let messagingTimeout: Float = 0.1
    /// 监听的通知，理由见文件头。
    private static let notifications = [kAXWindowCreatedNotification, kAXWindowMovedNotification]
    /// 窗口刚创建时位置或尺寸可能还没设好：没有落在左下角时，再等这么多毫秒重读（累计 0、4、10 毫秒）。
    private static let creationRetries: [UInt32] = [0, 4, 6]
    /// 监听失败后隔多久再试。输入法刚启动时可能还没准备好应答 AX。
    private static let retryInterval: Duration = .seconds(5)
    /// 1 秒内最多移动这么多次，超过说明有别的程序也在移动候选框。
    private static let maxMovesPerSecond = 60
    /// 发现争抢后停多久。
    private static let contentionPause: Duration = .seconds(5)
    /// 等线程启动的最长时间。
    private static let threadTimeout: DispatchTimeInterval = .seconds(1)

    /// 与主线程共用的状态。
    private let state: OSAllocatedUnfairLock<ImeFollowState>
    /// 移动线程的运行循环。
    private var runLoop: CFRunLoop?
    /// 已监听的输入法：PID → AX 观察者。
    private var observers: [Int32: AXObserver] = [:]
    /// 监听失败的输入法：PID → 下次可以再试的时刻。
    private var retryAfter: [Int32: ContinuousClock.Instant] = [:]
    /// 已经记过「第一次移动」日志的客户端窗口。
    private var reported: Set<WindowID> = []
    /// 当前这一秒的起点与其中的移动次数。
    private var moveWindow = (start: ContinuousClock.now, count: 0)
    /// 发现争抢后，到这个时刻之前不移动。
    private var pausedUntil: ContinuousClock.Instant?
    /// 日志。
    private let log = PlatformLog.logger("ImeFollow")

    /// 用共用状态建一个对象，`start()` 后才有线程。
    init(state: OSAllocatedUnfairLock<ImeFollowState>) {
        self.state = state
    }

    // MARK: - 主线程调用

    /// 启动移动线程，等它的运行循环就绪。
    func start() {
        let ready = DispatchSemaphore(value: 0)
        let thread = Thread { [self] in
            runLoop = CFRunLoopGetCurrent()
            // 没有输入法在运行时一个观察者也没有，运行循环没有事件源会立即返回，所以放一个空的事件源占位。
            var context = CFRunLoopSourceContext()
            CFRunLoopAddSource(CFRunLoopGetCurrent(), CFRunLoopSourceCreate(nil, 0, &context), .defaultMode)
            ready.signal()
            CFRunLoopRun()
        }
        thread.name = "EVEOPreview.ImeFollow"
        thread.qualityOfService = .userInteractive
        thread.start()
        if ready.wait(timeout: .now() + Self.threadTimeout) == .timedOut {
            log.error("候选框跟随的线程没有在 1 秒内就绪")
        }
    }

    /// 移除全部观察者并结束线程。立即返回，收尾在移动线程上做。
    func stop() {
        perform { [self] in
            for pid in Array(observers.keys) { detach(pid) }
            CFRunLoopStop(CFRunLoopGetCurrent())
        }
    }

    /// 按正在运行的输入法增减监听。
    func sync(_ inputMethods: [InputMethod]) {
        perform { [self] in
            let pids = Set(inputMethods.map(\.pid))
            for pid in Array(observers.keys) where !pids.contains(pid) { detach(pid) }
            retryAfter = retryAfter.filter { pids.contains($0.key) }
            for inputMethod in inputMethods where observers[inputMethod.pid] == nil { attach(inputMethod) }
            // 客户端关掉后忘掉它，窗口号以后可能被别的客户端复用。
            let clients = state.withLock { $0.context?.clients ?? [:] }
            reported = reported.filter { clients[$0] != nil }
        }
    }

    /// 把一段工作排到移动线程上。
    private func perform(_ work: @escaping @Sendable () -> Void) {
        guard let runLoop else { return }
        CFRunLoopPerformBlock(runLoop, CFRunLoopMode.defaultMode.rawValue) { autoreleasepool(invoking: work) }
        CFRunLoopWakeUp(runLoop)
    }

    // MARK: - 监听

    /// 监听一个输入法进程的窗口。任一步失败都放弃，隔一段时间再试。
    private func attach(_ inputMethod: InputMethod) {
        let pid = inputMethod.pid
        if let retry = retryAfter[pid], ContinuousClock.now < retry { return }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, Self.messagingTimeout)
        var created: AXObserver?
        var error = AXObserverCreate(pid, imeObserverCallback, &created)
        if let created {
            let pointer = Unmanaged.passUnretained(self).toOpaque()
            for name in Self.notifications where error == .success {
                error = AXObserverAddNotification(created, app, name as CFString, pointer)
            }
        }
        guard let observer = created, error == .success else {
            // 只在第一次失败时记日志，避免每隔几秒重复一条。
            if retryAfter[pid] == nil {
                log.error("监听输入法 \(inputMethod.bundleIdentifier, privacy: .public) 失败：错误码 \(error.rawValue)")
            }
            retryAfter[pid] = ContinuousClock.now + Self.retryInterval
            return
        }
        CFRunLoopAddSource(CFRunLoopGetCurrent(), AXObserverGetRunLoopSource(observer), .defaultMode)
        observers[pid] = observer
        retryAfter[pid] = nil
        log.info("已监听输入法 \(inputMethod.bundleIdentifier, privacy: .public)")
    }

    /// 停止监听一个输入法。观察者释放时，系统移除它登记的全部通知。
    private func detach(_ pid: Int32) {
        guard let observer = observers.removeValue(forKey: pid) else { return }
        CFRunLoopRemoveSource(CFRunLoopGetCurrent(), AXObserverGetRunLoopSource(observer), .defaultMode)
    }

    // MARK: - 移动

    /// 输入法的窗口刚创建或移动过：落在显示器左下角、前台又是客户端时，移到锚点旁边。
    fileprivate func windowChanged(_ element: AXUIElement, created: Bool) {
        // 在其他应用里打字时到此为止，连位置都不读。
        guard state.withLock({ $0.context?.frontmost }) != nil else { return }
        AXUIElementSetMessagingTimeout(element, Self.messagingTimeout)
        guard let rect = fallbackRect(element, retries: created ? Self.creationRetries : [0]) else { return }
        // 等待期间前台可能换了，重新取一次。
        guard let context = state.withLock({ $0.context }), let window = context.frontmost,
              let pid = context.clients[window], let windowRect = Self.windowRect(window, pid: pid),
              let anchor = state.withLock({ $0.book.resolve(window: window, rect: windowRect) }),
              let area = ImePlacement.area(anchor: anchor, window: windowRect, screens: context.screens) else { return }
        let origin = ImePlacement.origin(anchor: anchor, size: rect.size, area: area)
        var target = CGPoint(x: origin.x.rounded(), y: origin.y.rounded())
        // 锚点本来就在左下角附近时，移动后仍算「落在左下角」；已在目标位置就不再动，否则会一直循环。
        guard abs(target.x - rect.x) >= 1 || abs(target.y - rect.y) >= 1, allowMove() else { return }
        guard let value = AXValueCreate(.cgPoint, &target) else { return }
        let error = AXUIElementSetAttributeValue(element, kAXPositionAttribute as CFString, value)
        guard reported.insert(window).inserted else { return }
        if error == .success {
            log.info("客户端窗口 \(window.rawValue)：第一次移动候选框")
        } else {
            log.error("客户端窗口 \(window.rawValue)：移动候选框失败，错误码 \(error.rawValue)")
        }
    }

    /// 读窗口的矩形，落在显示器左下角时返回它。`retries` 是每次读之前等待的毫秒数。
    private func fallbackRect(_ element: AXUIElement, retries: [UInt32]) -> ScreenRect? {
        let screens = state.withLock { $0.context?.screens ?? [] }
        for delay in retries {
            if delay > 0 { usleep(delay * 1000) }
            if let rect = Self.axRect(element), ImePlacement.isFallback(rect, screens: screens) { return rect }
        }
        return nil
    }

    /// 计一次移动，返回是否允许。1 秒内移动过多时停一段时间，不与别的程序争抢。
    private func allowMove() -> Bool {
        let now = ContinuousClock.now
        if let pausedUntil, now < pausedUntil { return false }
        if now - moveWindow.start > .seconds(1) { moveWindow = (now, 0) }
        moveWindow.count += 1
        guard moveWindow.count > Self.maxMovesPerSecond else { return true }
        pausedUntil = now + Self.contentionPause
        log.error("1 秒内移动候选框超过 \(Self.maxMovesPerSecond) 次，暂停 5 秒")
        return false
    }

    /// 用一次 AX 调用读窗口的位置与尺寸。AX 的坐标与 Core 相同（左上原点、y 向下）。
    private static func axRect(_ element: AXUIElement) -> ScreenRect? {
        var values: CFArray?
        let names = [kAXPositionAttribute, kAXSizeAttribute] as CFArray
        guard AXUIElementCopyMultipleAttributeValues(element, names, [], &values) == .success,
              let list = values as? [AnyObject], list.count == 2,
              // 单个属性读不到时，数组里是空值，或内容是错误码的 AXValue；后者由下面的 AXValueGetValue 拒绝。
              list.allSatisfy({ CFGetTypeID($0) == AXValueGetTypeID() }) else { return nil }
        var origin = CGPoint.zero
        var size = CGSize.zero
        // 上面已核对类型，强制转换不会失败。
        guard AXValueGetValue(list[0] as! AXValue, .cgPoint, &origin),
              AXValueGetValue(list[1] as! AXValue, .cgSize, &size) else { return nil }
        return CoordinateConversion.screenRect(CGRect(origin: origin, size: size))
    }

    /// 现读一个窗口的矩形；窗口不存在或不属于 `pid`（窗口号被复用）时返回 nil。任何线程都能调用。
    static func windowRect(_ window: WindowID, pid: Int32) -> ScreenRect? {
        guard let list = CGWindowListCopyWindowInfo([.optionIncludingWindow], window.rawValue) as? [[String: Any]],
              let entry = list.first, (entry[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == pid,
              let bounds = entry[kCGWindowBounds as String] as? NSDictionary,
              let rect = CGRect(dictionaryRepresentation: bounds as CFDictionary) else { return nil }
        return CoordinateConversion.screenRect(rect)
    }
}

/// AX 观察者的 C 回调，在移动线程上调用。`refcon` 是 ImeCandidateMover 的非持有指针，线程存活期间一直有效。
private func imeObserverCallback(_ observer: AXObserver, _ element: AXUIElement, _ notification: CFString,
                                 _ refcon: UnsafeMutableRawPointer?) {
    guard let refcon else { return }
    let mover = Unmanaged<ImeCandidateMover>.fromOpaque(refcon).takeUnretainedValue()
    autoreleasepool {
        mover.windowChanged(element, created: notification as String == kAXWindowCreatedNotification)
    }
}
