// SPDX-License-Identifier: GPL-3.0-or-later
//
// 输入法候选框的锚点（docs/design-ime-follow.md 3.1 节、3.2 节）：用户在客户端里最后一次左键单击的位置。
// EVE 不提供真正的输入光标，而用户打字前通常先点一下输入框，所以单击的位置就是输入框的位置。
// 拖动（转视角、框选、拖窗口）不算单击，否则转一次视角候选框就跑到太空里去了。
// 锚点存成相对窗口左上角的偏移，窗口移动后仍然有效；窗口缩放后界面会重排，旧偏移作废。
//
// 与 windows/crates/eveo-core/src/ime_follow/anchor.rs 对应，两端行为相同，
// 共用用例在 shared/fixtures/ime-follow。

import Foundation

/// 各客户端的锚点，与还没松开的一次按下。
public struct ImeAnchorBook: Sendable, Equatable {
    /// 按下与松开之间横向或纵向移动超过这么多（逻辑像素）就是拖动。
    public static let dragThreshold: Double = 6
    /// 窗口宽、高相差不超过这么多时算没有缩放过。
    static let sizeTolerance: Double = 1

    /// 一个锚点。
    private struct Anchor: Sendable, Equatable {
        /// 相对窗口矩形左上角的偏移。
        var offset: ScreenPoint
        /// 记下时窗口矩形的尺寸。
        var size: ScreenSize

        /// 窗口现在是 `rect` 时锚点的屏幕位置；尺寸变过时返回 nil。
        func position(in rect: ScreenRect) -> ScreenPoint? {
            guard abs(size.width - rect.width) <= sizeTolerance,
                  abs(size.height - rect.height) <= sizeTolerance else { return nil }
            return ScreenPoint(x: rect.x + offset.x, y: rect.y + offset.y)
        }
    }

    /// 左键按下的位置；松开或取消后清空。
    private var pressed: ScreenPoint?
    /// 每个客户端窗口自己的锚点。
    private var anchors: [WindowID: Anchor] = [:]
    /// 最近一次记下的锚点，不论哪个客户端；没有自己的锚点时借用它。
    private var latest: Anchor?

    /// 建一本空的锚点簿。
    public init() {}

    /// 左键按下。
    public mutating func press(_ point: ScreenPoint) {
        pressed = point
    }

    /// 放弃这次按下：松开时指针不在客户端上，或平台层认出这是一次拖动。
    public mutating func cancel() {
        pressed = nil
    }

    /// 左键在客户端 `window` 上松开。
    ///
    /// 是单击时把按下的位置记为锚点并返回真；是拖动、按下或松开的位置在矩形外、没有配对的按下时返回假。
    /// - Parameters:
    ///   - rect: 窗口此刻的矩形。
    ///   - scale: 显示器缩放；macOS 的坐标单位是点，恒为 1。
    @discardableResult
    public mutating func release(_ point: ScreenPoint, window: WindowID, rect: ScreenRect, scale: Double = 1) -> Bool {
        // 不论结果如何，这次按下都已用掉。
        defer { pressed = nil }
        guard let pressed, rect.contains(pressed), rect.contains(point) else { return false }
        let threshold = Self.dragThreshold * scale
        guard abs(point.x - pressed.x) <= threshold, abs(point.y - pressed.y) <= threshold else { return false }
        let anchor = Anchor(offset: ScreenPoint(x: pressed.x - rect.x, y: pressed.y - rect.y), size: rect.size)
        anchors[window] = anchor
        latest = anchor
        return true
    }

    /// 客户端 `window` 现在在 `rect` 时，候选框应跟随的位置。
    ///
    /// 先用它自己的锚点；没有或窗口缩放过时，借用最近一次在同样大小的客户端里记下的锚点
    /// （多开时各客户端的界面布局通常相同）；都没有时返回 nil，候选框不动。
    public func resolve(window: WindowID, rect: ScreenRect) -> ScreenPoint? {
        anchors[window]?.position(in: rect) ?? latest?.position(in: rect)
    }

    /// 只留下仍在线的客户端的锚点。「最近一次」不受影响，客户端重开后还能用上。
    public mutating func retain(_ online: (WindowID) -> Bool) {
        anchors = anchors.filter { online($0.key) }
    }
}
