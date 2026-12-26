// SPDX-License-Identifier: GPL-3.0-or-later
//
// 输入法候选框跟随（docs/design-ime-follow.md 第 5 节）的主线程部分：启停、单击的监听、输入法进程的核对。
// EVE 不告诉输入法光标在哪里，输入法只好把候选框放在显示器左下角；本功能把它移到最后一次单击的位置旁边。
//
// 单击用 `NSEvent.addGlobalMonitorForEvents` 监听。它是旁路监听：系统把事件的副本交给本应用，
// 不拖慢鼠标，也改不了事件；发给本应用自己窗口（缩略图、浮窗、设置）的事件收不到。
// 移动候选框在专用线程上做，见 ImeCandidateMover.swift。
//
// 没有客户端在线时不监听任何东西；停用时另外清掉记下的位置。

import AppKit
import EVEOPreviewCore
import os

/// 主线程与移动线程共用的状态，放在锁里。持锁时不调用 AX、CoreGraphics 等可能阻塞的接口。
struct ImeFollowState: Sendable {
    /// 当前的前台、客户端与屏幕；nil 表示停用，移动线程据此立即停手。
    var context: ImeFollowContext?
    /// 各客户端里最后一次单击的位置。
    var book = ImeAnchorBook()
}

/// 输入法候选框跟随的真实实现。
@MainActor public final class ImeCandidateFollower: ImeCandidateFollowing {
    /// 与移动线程共用的状态。
    private let state = OSAllocatedUnfairLock(initialState: ImeFollowState())
    /// 移动线程；没有在监听时为 nil。
    private var mover: ImeCandidateMover?
    /// 全局鼠标监听的句柄。
    private var mouseMonitor: Any?
    /// 这次按下的累计位移，用来认出光标被游戏定住时的拖动。
    private var drag = ImeDragTracker()
    /// 日志。
    private let log = PlatformLog.logger("ImeFollow")

    /// 建一个跟随器。第一次 `update` 且有客户端在线时才开始监听。
    public init() {}

    /// 按新的状态启动、更新或停止，见协议的说明。
    public func update(_ context: ImeFollowContext?) {
        state.withLock { state in
            state.context = context
            if let context {
                state.book.retain { context.clients[$0] != nil }
            } else {
                state.book = ImeAnchorBook()
            }
        }
        guard let context, !context.clients.isEmpty else {
            stop()
            return
        }
        start()
        // 输入法可能刚启动、退出或重启，每次更新都核对；名单没变时移动线程什么也不做。
        mover?.sync(Self.runningInputMethods())
    }

    // MARK: - 启停

    /// 开始监听鼠标并启动移动线程；已在运行时不动。
    private func start() {
        guard mover == nil else { return }
        let mover = ImeCandidateMover(state: state)
        mover.start()
        self.mover = mover
        mouseMonitor = NSEvent.addGlobalMonitorForEvents(
            matching: [.leftMouseDown, .leftMouseDragged, .leftMouseUp]) { [weak self] event in
            // 全局监听的回调固定在主线程上。
            MainActor.assumeIsolated { self?.handle(event) }
        }
        if mouseMonitor == nil { log.error("候选框跟随：鼠标监听没有建成，记不下单击的位置") }
        log.info("候选框跟随：开始")
    }

    /// 移除鼠标监听，让移动线程收尾后自行结束；没有在运行时不动。不等线程结束，停用后它不会再移动窗口。
    private func stop() {
        guard let mover else { return }
        mover.stop()
        self.mover = nil
        if let mouseMonitor { NSEvent.removeMonitor(mouseMonitor) }
        mouseMonitor = nil
        // 按下之后才停用时，松开收不到了，不留到下次启动。
        state.withLock { $0.book.cancel() }
        log.info("候选框跟随：停止")
    }

    // MARK: - 单击

    /// 处理一个鼠标事件。全局监听给的事件不属于本应用的窗口，`locationInWindow` 就是 AppKit 的屏幕坐标。
    private func handle(_ event: NSEvent) {
        switch event.type {
        case .leftMouseDown:
            drag.press()
            let point = Self.screenPoint(event)
            state.withLock { $0.book.press(point) }
        case .leftMouseDragged:
            drag.drag(deltaX: event.deltaX, deltaY: event.deltaY)
        case .leftMouseUp:
            release(event)
        default:
            break
        }
    }

    /// 左键松开：松开点下最上层的窗口是客户端、又不是拖动时，记下这次单击。
    ///
    /// 窗口按松开点归属，不看前台：点后台客户端时前台可能还没换过来。
    /// 矩形现读，不用登记表里最多旧 1 秒的那份，窗口可能刚被移动过。
    private func release(_ event: NSEvent) {
        let number = NSWindow.windowNumber(at: event.locationInWindow, belowWindowWithWindowNumber: 0)
        let clients = state.withLock { $0.context?.clients ?? [:] }
        guard !drag.isDrag, let id = UInt32(exactly: number).map(WindowID.init(rawValue:)), let pid = clients[id],
              let rect = ImeCandidateMover.windowRect(id, pid: pid) else {
            state.withLock { $0.book.cancel() }
            return
        }
        let point = Self.screenPoint(event)
        let recorded = state.withLock { $0.book.release(point, window: id, rect: rect) }
        if recorded { log.debug("客户端窗口 \(id.rawValue)：记下单击的位置") }
    }

    /// 事件的位置，换成 Core 的全局屏幕坐标。
    private static func screenPoint(_ event: NSEvent) -> ScreenPoint {
        CoordinateConversion.screenPoint(appKitPoint: event.locationInWindow,
                                         primaryScreenHeight: CoordinateConversion.primaryScreenHeight)
    }

    // MARK: - 输入法进程

    /// 正在运行的输入法。系统要求输入法的 bundle id 含 `.inputmethod.`。
    ///
    /// 不看「当前输入源」：后台应用读到的不可靠。
    private static func runningInputMethods() -> [ImeCandidateMover.InputMethod] {
        NSWorkspace.shared.runningApplications.compactMap { app in
            guard let id = app.bundleIdentifier, id.contains(".inputmethod."), app.processIdentifier > 0,
                  showsCandidates(app.bundleURL) else { return nil }
            return ImeCandidateMover.InputMethod(pid: app.processIdentifier, bundleIdentifier: id)
        }
    }

    /// 这个程序包会不会显示候选框。第三方输入法通常是 `.app`，一律算会。
    ///
    /// 系统自带的拼音、注音、日语、韩语输入法是 `.appex` 扩展（2026-12-26 在 macOS 27.0.1 上实测），
    /// 扩展点都是 `com.apple.textinputmethod-services`。输入法附带的其他扩展没有候选框，
    /// 例如微信输入法的访达扩展，扩展点是 `com.apple.FinderSync`。
    private static func showsCandidates(_ url: URL?) -> Bool {
        guard let url, url.pathExtension == "appex" else { return true }
        let info = Bundle(url: url)?.object(forInfoDictionaryKey: "NSExtension") as? [String: Any]
        // 读不到扩展点（别的系统版本可能换了写法）时也算会：多监听一个进程没有害处，漏掉就不跟随了。
        guard let point = info?["NSExtensionPointIdentifier"] as? String else { return true }
        return point == "com.apple.textinputmethod-services"
    }
}
