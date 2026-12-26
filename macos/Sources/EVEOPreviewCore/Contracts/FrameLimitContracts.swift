// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「帧率与负载」用到的平台协议（docs/design-fps-limit.md 第 4 节）。实现在 EVEOPreviewPlatform 的 FrameLimit/，
// 演示模式用 App 的 FakeFrameLimitServices。

import Foundation

/// 后台客户端的脉冲暂停。全部方法在主线程调用。
@MainActor public protocol ProcessPacing: AnyObject {
    /// 限帧做不下去时在主线程调用（守护进程起不来或断开）。调用时全部客户端已经放行。
    var onFailure: (@MainActor () -> Void)? { get set }
    /// 换成这一份名单：PID → 每个周期运行多少毫秒。不在名单里的客户端立即放行。
    /// 返回假表示做不下去，没有客户端受限。
    @discardableResult func apply(_ runs: [Int32: Double]) -> Bool
    /// 续期。主线程超过 2 秒没有续期时，全部客户端自动放行，续期后恢复。
    func renewLease()
    /// 某个客户端累计被临时放行过几次（读窗口状态等）。两次读数相同，说明期间一直受限。
    func holdCount(_ pid: Int32) -> Int
    /// 立即放行全部客户端，返回后不会再有暂停。
    func releaseAll()
    /// 给刚发现的客户端补发一次「继续」：上次本应用与守护进程同时被强制结束时，它可能还停着。
    func recover(_ pid: Int32)
}

/// 显示器的刷新率。全部方法在主线程调用。坐标是 Core 的全局屏幕坐标。
@MainActor public protocol DisplayRateControlling: AnyObject {
    /// 各显示器在当前分辨率下能选的刷新率（取整），去重，从高到低。
    func availableRates() -> [Int]
    /// 把这些矩形所在的显示器切到 `hz`，其余恢复。`hz` 为 0 或没有矩形时全部恢复。
    func apply(hz: Int, windows: [ScreenRect])
    /// 系统唤醒后调用：显示模式可能已被系统改回，下一次 `apply` 重新核对。
    func systemDidWake()
}

/// 进程负载的读取。
public protocol LoadSampling: Sendable {
    /// 读这些进程的累计值。读不到的进程不在结果里。
    func counters(for pids: [Int32]) async -> [Int32: LoadCounters]
    /// 进程已经运行了多少秒；读不到时为 nil。
    func age(of pid: Int32) -> Double?
}
