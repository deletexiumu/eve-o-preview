// SPDX-License-Identifier: GPL-3.0-or-later
//
// 候选框跟随里只有 macOS 用的两条规则（docs/design-ime-follow.md 第 5 节）：
// 哪些窗口算落在显示器左下角，以及光标不动时怎么认出拖动。两端共用的规则见 SharedImeFollowFixtureTests.swift。

import Testing
import EVEOPreviewCore

/// macOS 独有的候选框跟随规则。
struct ImeFollowMacTests {
    /// 主屏 1728×1117，左侧有一块副屏，与开发机的排列相同。
    private static let screens = [
        ScreenInfo(frame: ScreenRect(x: 0, y: 0, width: 1728, height: 1117),
                   visibleFrame: ScreenRect(x: 0, y: 33, width: 1728, height: 1020), scale: 2, isMain: true),
        ScreenInfo(frame: ScreenRect(x: -1712, y: -83, width: 1712, height: 1070),
                   visibleFrame: ScreenRect(x: -1712, y: -53, width: 1712, height: 1040), scale: 2, isMain: false),
    ]

    /// 左上角在 (x, y) 的 510×32 候选框是否算落在显示器左下角。
    private static func isFallback(_ x: Double, _ y: Double) -> Bool {
        ImePlacement.isFallback(ScreenRect(x: x, y: y, width: 510, height: 32), screens: screens)
    }

    /// 微信输入法的实测位置 (0, 1077) 与边界上的位置都算。
    @Test func fallbackPositions() {
        #expect(Self.isFallback(0, 1077))
        // 左边距 40、下边距 60 是上限。
        #expect(Self.isFallback(40, 1025))
        #expect(!Self.isFallback(41, 1077))
        #expect(!Self.isFallback(0, 1024))
        // 下边超出屏幕、上边还接着屏幕底边。
        #expect(Self.isFallback(0, 1117))
        #expect(!Self.isFallback(0, 1118))
    }

    /// 苹果的简体拼音把候选框放在打字窗口所在显示器的左下角，实测副屏上是 (-1712, 959)，尺寸 397×28。
    @Test func secondDisplayFallback() {
        #expect(ImePlacement.isFallback(ScreenRect(x: -1712, y: 959, width: 397, height: 28), screens: Self.screens))
        // 副屏里不在左下角的位置不算。
        #expect(!Self.isFallback(-1671, 955))
        #expect(!Self.isFallback(-1712, 890))
    }

    /// 上下排列的两个显示器：贴着下方显示器顶边的窗口不算上方显示器的左下角。
    @Test func stackedDisplays() {
        let upper = ScreenInfo(
            frame: ScreenRect(x: 0, y: 0, width: 1728, height: 1117),
            visibleFrame: ScreenRect(x: 0, y: 33, width: 1728, height: 1084), scale: 1, isMain: true
        )
        let lower = ScreenInfo(
            frame: ScreenRect(x: 0, y: 1117, width: 1728, height: 1080),
            visibleFrame: ScreenRect(x: 0, y: 1117, width: 1728, height: 1080), scale: 1, isMain: false
        )
        let window = ScreenRect(x: 0, y: 1117, width: 510, height: 32)
        #expect(!ImePlacement.isFallback(window, screens: [upper, lower]))
        #expect(ImePlacement.isFallback(window, screens: [upper]))
    }

    /// 应用给出了正确位置的候选框、左侧副屏里的窗口、还没有尺寸的窗口都不算。
    @Test func otherPositions() {
        #expect(!Self.isFallback(650, 575))
        #expect(!Self.isFallback(-300, 1000))
        #expect(!ImePlacement.isFallback(ScreenRect(x: 0, y: 1077, width: 0, height: 0), screens: Self.screens))
        #expect(!ImePlacement.isFallback(ScreenRect(x: 0, y: 1077, width: 510, height: 32), screens: []))
    }

    /// 累计位移到 6 仍是单击，超过才算拖动；一次按下的位移不带到下一次。
    @Test func dragByDelta() {
        var tracker = ImeDragTracker()
        tracker.press()
        tracker.drag(deltaX: 3, deltaY: -2)
        tracker.drag(deltaX: 3, deltaY: -4)
        #expect(!tracker.isDrag)
        tracker.drag(deltaX: 1, deltaY: 0)
        #expect(tracker.isDrag)
        tracker.press()
        #expect(!tracker.isDrag)
    }

    /// 转一圈视角后回到原处仍是拖动。
    @Test func dragAndReturn() {
        var tracker = ImeDragTracker()
        tracker.press()
        tracker.drag(deltaX: 0, deltaY: 80)
        tracker.drag(deltaX: 0, deltaY: -80)
        #expect(tracker.isDrag)
    }
}
