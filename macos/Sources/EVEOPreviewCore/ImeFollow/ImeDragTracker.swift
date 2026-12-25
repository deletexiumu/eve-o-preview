// SPDX-License-Identifier: GPL-3.0-or-later
//
// 光标不动的拖动（docs/design-ime-follow.md 第 5 节，macOS 独有）。
// 游戏可以把光标定住（`CGAssociateMouseAndMouseCursorPosition`，EVE 的 `_trinity_metal.so` 导入了它），
// 这时按着左键转视角，按下与松开的坐标相同，单看坐标会当成单击。
// 事件里的位移量（`deltaX`、`deltaY`）不受光标定住的影响，所以另外累加它来认出拖动。

import Foundation

/// 一次按下期间鼠标的累计位移。
public struct ImeDragTracker: Sendable, Equatable {
    /// 累计的横向位移。
    private var x: Double = 0
    /// 累计的纵向位移。
    private var y: Double = 0
    /// 这次按下是否已算拖动。拖出去再拖回来仍是拖动，所以只在下次按下时清掉。
    public private(set) var isDrag = false

    /// 建一个没有位移的记录。
    public init() {}

    /// 左键按下：重新开始累计。
    public mutating func press() {
        self = ImeDragTracker()
    }

    /// 按着左键移动了一段。任一方向的累计位移超过阈值时算拖动，阈值与单击的判定相同。
    public mutating func drag(deltaX: Double, deltaY: Double) {
        x += deltaX
        y += deltaY
        if abs(x) > ImeAnchorBook.dragThreshold || abs(y) > ImeAnchorBook.dragThreshold { isDrag = true }
    }
}
