// SPDX-License-Identifier: GPL-3.0-or-later
//
// 候选框摆在锚点旁边的哪里、允许摆放的范围取多大（docs/design-ime-follow.md 3.3 节），
// 以及哪些窗口算「落在显示器左下角」的候选框（第 5 节，macOS 独有）。
// 前两项与 windows/crates/eveo-core/src/ime_follow/mod.rs 对应，共用用例在 shared/fixtures/ime-follow。
// 坐标是全局屏幕坐标（左上原点、y 向下）；返回小数，取整由平台层做。

import Foundation

/// 候选框的摆放规则。
public enum ImePlacement {
    /// 候选框与可用范围边缘至少留这么宽（逻辑像素，下同）。
    static let margin: Double = 8
    /// 候选框左边比锚点偏左这么多：第一个候选词的编号大致对着单击的位置。
    static let shiftLeft: Double = 16
    /// 放在下方时，候选框上边与锚点的距离：让出 EVE 画拼音的那一行。
    static let gapBelow: Double = 26
    /// 翻到上方时，候选框下边与锚点的距离。单击的可能是输入框底边，那时 EVE 画的拼音在锚点上方，要让出它。
    static let gapAbove: Double = 65
    /// 窗口盖满显示器的判定误差。
    static let coverTolerance: Double = 1
    /// 算作「落在显示器左下角」的最大左边距。
    static let fallbackLeft: Double = 40
    /// 算作「落在显示器左下角」的最大下边距。
    static let fallbackBottom: Double = 60

    /// 候选框的左上角。默认放在锚点下方，放不下时翻到上方；最后夹进 `area`。
    ///
    /// - Parameters:
    ///   - area: 允许摆放的范围，见 `area(anchor:window:screens:)`。
    ///   - scale: 显示器缩放；macOS 恒为 1。
    public static func origin(anchor: ScreenPoint, size: ScreenSize, area: ScreenRect, scale: Double = 1) -> ScreenPoint {
        let inset = margin * scale
        let x = clamp(anchor.x - shiftLeft * scale, area.minX + inset, area.maxX - size.width - inset)
        // 屏幕底部放不下：翻到输入行上方，EVE 的聊天框常在屏幕最下面，这是常见情况。
        let below = anchor.y + gapBelow * scale
        let fits = below + size.height <= area.maxY - inset
        let y = fits ? below : anchor.y - size.height - gapAbove * scale
        return ScreenPoint(x: x, y: clamp(y, area.minY + inset, area.maxY - size.height - inset))
    }

    /// 候选框允许摆放的范围：锚点所在显示器（在所有显示器之外时取最近的）的可用范围；
    /// 客户端盖满整个显示器时菜单栏与程序坞不可见，用显示器的全部范围。没有显示器时返回 nil。
    public static func area(anchor: ScreenPoint, window: ScreenRect, screens: [ScreenInfo]) -> ScreenRect? {
        guard let screen = screens.nearest(to: anchor) else { return nil }
        let frame = screen.frame
        let covers = window.minX <= frame.minX + coverTolerance && window.minY <= frame.minY + coverTolerance
            && window.maxX >= frame.maxX - coverTolerance && window.maxY >= frame.maxY - coverTolerance
        return covers ? frame : screen.visibleFrame
    }

    /// 输入法的窗口是否落在某个显示器的左下角。应用不提供输入位置时，输入法把候选框放在这里，只有这样的窗口才移动。
    ///
    /// 微信输入法与苹果的日语输入法固定用主屏；苹果的简体拼音、注音、韩语输入法用打字窗口所在的显示器
    /// （2026-12-26 在 macOS 27.0.1 上实测），所以每个显示器都要比对。
    /// 下边超出屏幕、但仍与屏幕底边相接的窗口也算：不是每个输入法都会把候选框拉回屏幕内。
    /// 尺寸是空的窗口还没有摆好，不算。
    public static func isFallback(_ rect: ScreenRect, screens: [ScreenInfo]) -> Bool {
        guard !rect.isEmpty else { return false }
        return screens.contains { screen in
            let left = rect.minX - screen.frame.minX
            let bottom = screen.frame.maxY - rect.maxY
            // 左边留 1 点误差；再往左就是左侧另一个显示器里的窗口了。
            guard left >= -1, left <= fallbackLeft, bottom >= -rect.height, bottom <= fallbackBottom else { return false }
            // 整个在这个显示器下边之外：正下方若还有显示器，它其实是贴着那个显示器顶边的窗口。
            return bottom > -rect.height || !screens.contains { $0.frame.contains(ScreenPoint(x: rect.midX, y: rect.minY)) }
        }
    }

    /// 夹到 [low, high]；范围比候选框还小（high < low）时取 low，保证左上角可见。
    private static func clamp(_ value: Double, _ low: Double, _ high: Double) -> Double {
        max(min(value, high), low)
    }
}
