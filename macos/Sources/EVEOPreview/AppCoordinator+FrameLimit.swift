// SPDX-License-Identifier: GPL-3.0-or-later
//
// 协调器的限帧部分（docs/design-fps-limit.md 第 4 节）：把客户端、前台、悬停与设置交给 `FrameLimitController`，
// 并在用户点别的客户端窗口时先放行它。

import AppKit
import EVEOPreviewCore
import EVEOPreviewPlatform

extension AppCoordinator {
    /// 接上限帧总控的回调。
    func startFrameLimit() {
        frameLimit.onActivityChange = { [weak self] in
            self?.updateBackgroundActivity()
            self?.updateFrameLimitMouseMonitor()
        }
        frameLimit.onCaptureChange = { [weak self] in self?.setNeedsReplan() }
        updateFrameLimit()
    }

    /// 把现状交给限帧总控。前台、客户端、悬停或设置变化后调用；轮询也会经过，作为兜底。
    func updateFrameLimit() {
        guard !isStopped else { return }
        let hovered = session.hoveredWindow.flatMap { registry.client(withID: $0)?.pid }
        frameLimit.update(FrameLimitController.Context(
            clients: registry.clients, frontmost: frontmost, hoveredPID: hovered,
            settings: config.config.general.framePacing ?? FramePacingSettings()))
    }

    /// 放行全部客户端并恢复显示器。退出的第一步同步调用，早于一切可能卡住的步骤。
    func stopFrameLimit() {
        frameLimit.stop()
        updateFrameLimitMouseMonitor()
    }

    /// 限帧期间监听别处的鼠标左键按下。旁路监听，改不了事件，也收不到发给本应用窗口的事件。
    private func updateFrameLimitMouseMonitor() {
        let needed = frameLimit.needsBackgroundActivity
        if needed, frameLimitMouseMonitor == nil {
            frameLimitMouseMonitor = NSEvent.addGlobalMonitorForEvents(matching: .leftMouseDown) { [weak self] _ in
                // 全局监听的回调固定在主线程上。
                MainActor.assumeIsolated { self?.mousePressedElsewhere() }
            }
        } else if !needed, let monitor = frameLimitMouseMonitor {
            NSEvent.removeMonitor(monitor)
            frameLimitMouseMonitor = nil
        }
    }

    /// 在别的应用的窗口上按下了左键。
    private func mousePressedElsewhere() {
        let height = NSScreen.screens.first?.frame.height ?? 0
        frameLimit.mousePressed(at: CoordinateConversion.screenPoint(appKitPoint: NSEvent.mouseLocation,
                                                                     primaryScreenHeight: height))
    }
}
