// SPDX-License-Identifier: GPL-3.0-or-later
//
// 探针的 imefollow 命令（docs/design-ime-follow.md 第 5 节）：对指定的一个窗口运行应用自己的候选框跟随，
// 不建缩略图、不读配置，所以能与正在运行的正式版同时使用。窗口由参数指定，不要求是 EVE 客户端，
// 可以用返回零矩形的测试窗口代替。
// 前台每 50 毫秒读一次目标进程的 `kAXFrontmostAttribute`；正式版由前台通知驱动。
// 日志打到终端：监听了哪个输入法、记下单击的位置、第一次移动。命令本身不点击、不打字。

import AppKit
import EVEOPreviewCore
import EVEOPreviewPlatform

/// imefollow 命令的实现。
@MainActor enum ImeFollowProbe {
    /// 把日志打印到终端的输出目标。
    private struct TerminalSink: LogSink {
        /// 只打印候选框跟随的日志。
        func write(_ record: LogRecord) {
            guard record.category == "ImeFollow" else { return }
            print(String(format: "%.1f %@", record.date.timeIntervalSince1970 * 1000, record.text))
        }

        /// 终端按行输出，没有要另外冲刷的缓冲。
        func flush() {}
    }

    /// 执行 imefollow 命令，返回进程退出码。用法：`imefollow <pid> <windowID> [秒数]`，秒数默认 20。
    static func run(_ args: [String]) async -> Int32 {
        guard args.count >= 2, let pid = Int32(args[0]), let number = UInt32(args[1]) else {
            print("用法：EVEOProbe imefollow <pid> <windowID> [秒数]")
            return 2
        }
        guard AXIsProcessTrusted() else {
            print("没有辅助功能权限")
            return 1
        }
        setvbuf(stdout, nil, _IOLBF, 0)
        PlatformLog.setMinimumLevel(.debug)
        PlatformLog.install(TerminalSink())
        let seconds = args.count > 2 ? Double(args[2]) ?? 20 : 20
        let window = WindowID(rawValue: number)
        let follower = ImeCandidateFollower()
        let started = ContinuousClock.now
        while ContinuousClock.now - started < .seconds(seconds) {
            let isFront = await Probe.ax.isFrontmost(pid: pid) == true
            follower.update(ImeFollowContext(clients: [window: pid], frontmost: isFront ? window : nil,
                                             screens: Probe.workspace.screens()))
            try? await Task.sleep(for: .milliseconds(50))
        }
        follower.update(nil)
        return 0
    }
}
