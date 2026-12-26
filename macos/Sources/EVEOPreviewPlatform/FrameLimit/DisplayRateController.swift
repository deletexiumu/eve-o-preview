// SPDX-License-Identifier: GPL-3.0-or-later
//
// 前台客户端的限帧：把客户端所在的显示器切到更低的刷新率（docs/design-fps-limit.md 4.4 节）。
// 客户端开着垂直同步时，帧率等于刷新率。前台客户端不能用脉冲暂停，操作会一顿一顿。
//
// 用 `.forAppOnly` 切换：改动只在本进程活着时有效，崩溃或被强制结束后系统自己恢复，不用在磁盘上记原来的模式。
// 每次切换屏幕都会黑一下，所以切过的显示器一直保持到不再需要为止，不随窗口移动或最小化来回切。

import CoreGraphics
import EVEOPreviewCore
import Foundation

/// 基于 CoreGraphics 显示模式的刷新率控制。
@MainActor public final class DisplayRateController: DisplayRateControlling {
    /// 一台切过的显示器。
    private struct Switched {
        /// 原来的模式。
        var original: CGDisplayMode
        /// 我们设的模式。
        var applied: CGDisplayMode
    }

    /// 显示器 → 切换记录。
    private var switched: [CGDirectDisplayID: Switched] = [:]
    /// 用户在系统设置里自己改过的显示器：不和用户争，换了设置值才再动。
    private var leftAlone: Set<CGDirectDisplayID> = []
    /// 当前要求的刷新率。
    private var requestedHz = 0
    /// 日志。
    private let log = PlatformLog.logger("DisplayRate")

    /// 建一个控制器，不改动显示器。
    public init() {}

    public func availableRates() -> [Int] {
        var rates = Set<Int>()
        for display in Self.activeDisplays() {
            // 已经切过的显示器也按当前模式列：分辨率相同，能选的刷新率不变。
            guard let current = CGDisplayCopyDisplayMode(display) else { continue }
            for mode in Self.siblings(of: current, on: display) where mode.refreshRate >= 1 {
                rates.insert(Int(mode.refreshRate.rounded()))
            }
        }
        return rates.sorted(by: >)
    }

    public func apply(hz: Int, windows: [ScreenRect]) {
        if hz != requestedHz {
            requestedHz = hz
            leftAlone = []
            restore()
        }
        guard hz > 0, !windows.isEmpty else { return restore() }
        dropOverridden()
        // 已经切过的保持不动，只补上新出现客户端的显示器。
        for display in Self.displays(under: windows) where switched[display] == nil && !leftAlone.contains(display) {
            switchDisplay(display, to: hz)
        }
    }

    public func systemDidWake() {
        leftAlone = []
        // 睡眠期间模式被系统改回的：忘掉旧记录，下次核对时重新切。不能留给 dropOverridden 处理，
        // 它会当成用户自己改的，从此不再切。还是我们设的模式就留着记录，恢复时要用。
        switched = switched.filter { display, record in
            CGDisplayCopyDisplayMode(display)?.ioDisplayModeID == record.applied.ioDisplayModeID
        }
    }

    // MARK: - 私有

    /// 用户在系统设置里改过模式、或显示器已拔掉时，放弃记录，不再恢复。
    private func dropOverridden() {
        for (display, record) in switched {
            guard let current = CGDisplayCopyDisplayMode(display) else {
                switched[display] = nil
                continue
            }
            guard current.ioDisplayModeID != record.applied.ioDisplayModeID else { continue }
            switched[display] = nil
            leftAlone.insert(display)
            log.info("显示器 \(display) 的模式被改过，不再调整")
        }
    }

    /// 切一台显示器。没有对应的模式，或已经是这个刷新率时不动。
    private func switchDisplay(_ display: CGDirectDisplayID, to hz: Int) {
        guard let current = CGDisplayCopyDisplayMode(display) else { return }
        let target = Double(hz)
        // 59.94 与 60 取整后都是 60：选最接近的一个。
        guard abs(current.refreshRate - target) >= 0.5,
              let mode = Self.siblings(of: current, on: display)
                .filter({ abs($0.refreshRate - target) < 0.6 })
                .min(by: { abs($0.refreshRate - target) < abs($1.refreshRate - target) }) else { return }
        if Self.set(mode, on: display) {
            switched[display] = Switched(original: current, applied: mode)
            log.info("显示器 \(display) 切到 \(hz) 赫兹")
        } else {
            leftAlone.insert(display)
            log.error("显示器 \(display) 切到 \(hz) 赫兹失败")
        }
    }

    /// 恢复全部切过的显示器；用户后来自己改过的不动。
    private func restore() {
        guard !switched.isEmpty else { return }
        dropOverridden()
        for (display, record) in switched where !Self.set(record.original, on: display) {
            log.error("显示器 \(display) 恢复原来的刷新率失败")
        }
        switched = [:]
        leftAlone = []
    }

    /// 正在使用的显示器。
    private static func activeDisplays() -> [CGDirectDisplayID] {
        var ids = [CGDirectDisplayID](repeating: 0, count: 16)
        var count: UInt32 = 0
        guard CGGetActiveDisplayList(UInt32(ids.count), &ids, &count) == .success else { return [] }
        return Array(ids.prefix(Int(count)))
    }

    /// 每个矩形的中心落在哪台显示器上。Core 的坐标与 CoreGraphics 相同（左上原点）。
    private static func displays(under windows: [ScreenRect]) -> Set<CGDirectDisplayID> {
        Set(windows.compactMap { rect in
            var display: CGDirectDisplayID = 0
            var count: UInt32 = 0
            let center = CGPoint(x: rect.x + rect.width / 2, y: rect.y + rect.height / 2)
            guard CGGetDisplaysWithPoint(center, 1, &display, &count) == .success, count > 0 else { return nil }
            return display
        })
    }

    /// 与 `mode` 只差刷新率的模式：分辨率、像素数（缩放）与其他标志都相同，切换时窗口不会挪动。
    private static func siblings(of mode: CGDisplayMode, on display: CGDirectDisplayID) -> [CGDisplayMode] {
        // 不加这个选项时，系统不列出带缩放的重复模式，在 Retina 屏上就找不到对应的模式。
        let options = [kCGDisplayShowDuplicateLowResolutionModes as String: true] as CFDictionary
        let modes = CGDisplayCopyAllDisplayModes(display, options) as? [CGDisplayMode] ?? []
        // 「默认模式」的标志只有一个模式带，不参与比较。
        let ignored = UInt32(kDisplayModeDefaultFlag)
        return modes.filter {
            $0.isUsableForDesktopGUI() && $0.width == mode.width && $0.height == mode.height
                && $0.pixelWidth == mode.pixelWidth && $0.pixelHeight == mode.pixelHeight
                && $0.ioFlags & ~ignored == mode.ioFlags & ~ignored
        }
    }

    /// 设一台显示器的模式，只在本进程存在期间有效。
    private static func set(_ mode: CGDisplayMode, on display: CGDirectDisplayID) -> Bool {
        var config: CGDisplayConfigRef?
        guard CGBeginDisplayConfiguration(&config) == .success, let config else { return false }
        guard CGConfigureDisplayWithDisplayMode(config, display, mode, nil) == .success else {
            CGCancelDisplayConfiguration(config)
            return false
        }
        return CGCompleteDisplayConfiguration(config, .forAppOnly) == .success
    }
}
