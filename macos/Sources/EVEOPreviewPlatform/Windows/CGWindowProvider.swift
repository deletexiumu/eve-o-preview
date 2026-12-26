// SPDX-License-Identifier: GPL-3.0-or-later
//
// 窗口枚举（架构文档 6.2 节）。用 CGWindowList 找出 EVE 客户端进程的候选窗口（layer 0，全屏时另有 layer 25），
// 再用 AX 补全标题与最小化状态。actor 隔离，查询不占主线程。
// PID 一律取自 kCGWindowOwnerPID：NSRunningApplication.processIdentifier 对 EVE 进程返回 -1（事实 E5）。

import AppKit
import EVEOPreviewCore
import os

/// 基于 `CGWindowListCopyWindowInfo` 与 AX 的窗口枚举。
public actor CGWindowProvider: WindowProvider {
    /// EVE 客户端的 bundle id（事实 E4）。启动器的 bundle id 不同，自然被排除。
    public static let eveBundleIdentifier = "com.ccpgames.eveonline"

    /// 要枚举的应用的 bundle id。
    private let bundleIdentifier: String
    /// 读标题与最小化状态的 AX 执行者。
    private let ax: AXWorker
    /// 已确认属于目标 bundle id 的 PID。PID 从窗口列表消失时清除，防止 PID 复用后判断错误。
    private var targetPIDs: Set<Int32> = []
    /// 已确认不属于目标的 PID → 确认的时刻。否定结果过期后重新判断：
    /// 进程刚启动时 NSRunningApplication 可能还没登记，如果永久记住否定结果，这个客户端就再也认不出来。
    private var nonTargetCheckedAt: [Int32: ContinuousClock.Instant] = [:]
    /// 否定结果的有效期。
    static let nonTargetCacheLifetime: Duration = .seconds(30)
    /// PID → 上一轮 AX 读到的窗口状态。AX 超时或失败时沿用。
    private var lastAXStates: [Int32: [AXWindowState]] = [:]
    /// 限帧器，用来判断哪些客户端受限；探针单独使用本类时为 nil。
    private let holder: (any ProcessHolding)?
    /// 受限的客户端 → 上次读 AX 的时刻与当时它的窗口是否在屏幕上。
    private var pacedReads: [Int32: (at: ContinuousClock.Instant, isOnScreen: Bool)] = [:]
    /// 受限的客户端隔多久读一次 AX。读的时候要先放行它，每秒都读的话，省下的占用会还回去一大半。
    static let pacedReadInterval: Duration = .seconds(5)
    /// 日志。
    private let log = PlatformLog.logger("CGWindowProvider")

    /// 建一个窗口枚举器。
    ///
    /// - Parameters:
    ///   - ax: 共用的 AX 执行者。
    ///   - bundleIdentifier: 要枚举的应用，默认是 EVE 客户端。
    public init(ax: AXWorker, bundleIdentifier: String = CGWindowProvider.eveBundleIdentifier) {
        self.init(ax: ax, holder: nil, bundleIdentifier: bundleIdentifier)
    }

    /// 建一个窗口枚举器，对 holder 正在限制的客户端少读 AX。
    init(ax: AXWorker, holder: (any ProcessHolding)?,
         bundleIdentifier: String = CGWindowProvider.eveBundleIdentifier) {
        self.ax = ax
        self.holder = holder
        self.bundleIdentifier = bundleIdentifier
    }

    /// 返回 EVE 客户端进程的全部候选窗口（层级规则见 `isCandidateLayer`），有辅助功能权限时已用 AX 补全标题与最小化状态。
    /// 出错时返回空数组并记日志，不抛错。
    public func candidateWindows() async -> [WindowInfo] {
        var windows = cgWindows()
        if AXWorker.isTrusted {
            for pid in Set(windows.map(\.pid)).sorted() {
                await applyAXState(pid: pid, to: &windows)
            }
        }
        return windows
    }

    // MARK: - CGWindowList

    /// 第 1～3 步：枚举、按 layer 与 bundle id 过滤、填字段。
    private func cgWindows() -> [WindowInfo] {
        guard let raw = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]] else {
            log.error("CGWindowListCopyWindowInfo 返回空")
            return []
        }
        var seenPIDs = Set<Int32>()
        var result: [WindowInfo] = []
        for entry in raw {
            guard let pid = (entry[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value else { continue }
            seenPIDs.insert(pid)
            guard Self.isCandidateLayer(entry), isTargetProcess(pid),
                  let window = windowInfo(from: entry, pid: pid) else { continue }
            result.append(window)
        }
        // 进程退出后清掉它的缓存；PID 以后被别的进程复用时会重新判断。
        targetPIDs.formIntersection(seenPIDs)
        nonTargetCheckedAt = nonTargetCheckedAt.filter { seenPIDs.contains($0.key) }
        lastAXStates = lastAXStates.filter { seenPIDs.contains($0.key) }
        pacedReads = pacedReads.filter { seenPIDs.contains($0.key) }
        return result
    }

    /// 窗口层级是否可能是客户端主窗口，规则见 `ClientWindowSelector.isCandidateLayer`（含全屏时的 layer 25）。
    static func isCandidateLayer(_ entry: [String: Any]) -> Bool {
        guard let layer = (entry[kCGWindowLayer as String] as? NSNumber)?.intValue else { return false }
        let alpha = (entry[kCGWindowAlpha as String] as? NSNumber)?.doubleValue ?? 0
        return ClientWindowSelector.isCandidateLayer(layer, alpha: alpha)
    }

    /// 判断 PID 是否属于目标 bundle id。
    ///
    /// 肯定结果一直缓存到 PID 消失；明确的否定结果（取到了别的 bundle id）缓存 30 秒；
    /// 取不到进程或 bundle id 时不缓存，下一轮再判断。
    private func isTargetProcess(_ pid: Int32) -> Bool {
        if targetPIDs.contains(pid) { return true }
        let now = ContinuousClock.now
        if let checkedAt = nonTargetCheckedAt[pid], now - checkedAt < Self.nonTargetCacheLifetime { return false }
        // NSRunningApplication(processIdentifier:) 对 EVE 的真实 PID 能取到对象（事实 E5）。
        guard let found = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier else {
            nonTargetCheckedAt[pid] = nil
            return false
        }
        if found == bundleIdentifier {
            targetPIDs.insert(pid)
            nonTargetCheckedAt[pid] = nil
            return true
        }
        nonTargetCheckedAt[pid] = now
        return false
    }

    /// 把一条 CGWindowList 记录换成 `WindowInfo`。缺窗口 ID 或范围时返回 nil。
    private func windowInfo(from entry: [String: Any], pid: Int32) -> WindowInfo? {
        guard let number = (entry[kCGWindowNumber as String] as? NSNumber)?.uint32Value,
              let boundsDict = entry[kCGWindowBounds as String] as? NSDictionary,
              let bounds = CGRect(dictionaryRepresentation: boundsDict as CFDictionary) else { return nil }
        let name = entry[kCGWindowName as String] as? String
        // 不依赖辅助功能权限的全屏信号：前台的原生全屏窗口在 layer 1～25（实测 25）。layer 0 时不知道，
        // 由 AX 的 `AXFullScreen` 补上（在其他空间的全屏窗口也是 layer 0）。
        let layer = (entry[kCGWindowLayer as String] as? NSNumber)?.intValue ?? 0
        return WindowInfo(windowID: WindowID(rawValue: number), pid: pid,
                          title: (name?.isEmpty ?? true) ? nil : name,
                          frame: CoordinateConversion.screenRect(bounds),
                          isOnScreen: (entry[kCGWindowIsOnscreen as String] as? NSNumber)?.boolValue ?? false,
                          isMinimized: nil, isFullScreen: layer > 0 ? true : nil)
    }

    // MARK: - AX 补全

    /// 第 4 步：把该 PID 的 AX 窗口状态写到对应的 CG 窗口上。
    ///
    /// 标题相同的窗口优先；没有时写到该 PID 面积最大的窗口（补上标题）。
    /// AX 失败时沿用上一轮的值；上一轮也没有时，`isMinimized` 保持 nil。
    private func applyAXState(pid: Int32, to windows: inout [WindowInfo]) async {
        let states: [AXWindowState]
        if let previous = lastAXStates[pid], !shouldReadAX(pid: pid, windows: windows) {
            states = previous
        } else if var fresh = await ax.windowStates(pid: pid) {
            // 某一轮读不到全屏状态（批量读取里那一项失败）时沿用上一轮的值，免得面板层级与裁剪闪一下。
            if let previous = lastAXStates[pid] {
                for index in fresh.indices where fresh[index].isFullScreen == nil {
                    let match = previous.first { $0.title == fresh[index].title } ?? previous.first
                    fresh[index].isFullScreen = match?.isFullScreen
                }
            }
            states = fresh
            lastAXStates[pid] = fresh
        } else if let previous = lastAXStates[pid] {
            states = previous
        } else {
            return
        }
        for state in states {
            guard let index = targetIndex(for: state, pid: pid, in: windows) else { continue }
            if windows[index].title == nil { windows[index].title = state.title }
            windows[index].isMinimized = state.isMinimized
            // AX 读不到时保留窗口列表给出的判断（见 windowInfo(from:)）。
            if let isFullScreen = state.isFullScreen { windows[index].isFullScreen = isFullScreen }
        }
    }

    /// 这一轮要不要读该 PID 的 AX。不受限的客户端每轮都读；受限的隔 5 秒读一次，
    /// 或者在它的窗口出现、消失（最小化与还原）时读，其余时候沿用上次的结果。
    private func shouldReadAX(pid: Int32, windows: [WindowInfo]) -> Bool {
        guard let holder, holder.isPaced(pid) else {
            pacedReads[pid] = nil
            return true
        }
        let isOnScreen = windows.contains { $0.pid == pid && $0.isOnScreen }
        let now = ContinuousClock.now
        if let last = pacedReads[pid], last.isOnScreen == isOnScreen, now - last.at < Self.pacedReadInterval { return false }
        pacedReads[pid] = (now, isOnScreen)
        return true
    }

    /// AX 窗口对应的 CG 窗口下标：先按标题匹配，再取面积最大者。
    private func targetIndex(for state: AXWindowState, pid: Int32, in windows: [WindowInfo]) -> Int? {
        if let title = state.title,
           let index = windows.firstIndex(where: { $0.pid == pid && $0.title == title }) {
            return index
        }
        let indices = windows.indices.filter { windows[$0].pid == pid }
        return indices.max { windows[$0].frame.area < windows[$1].frame.area }
    }
}
