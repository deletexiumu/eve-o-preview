// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「帧率与负载」页的限帧设置，放在配置的 general.framePacing（docs/design-fps-limit.md 4.5 节）。
// macOS 独有：Windows 用显卡驱动限帧，设置在 general.frameCap，两端互不影响。
// 键缺失时 GeneralSettings 里是 nil，等同于全部取默认值；没碰过这一页的用户，配置文件与以前完全一样。

import Foundation

/// 限帧设置。
public struct FramePacingSettings: Sendable, Equatable, Codable {
    /// 是否限制后台客户端，默认关闭。
    public var enabled: Bool
    /// 后台客户端的目标帧数，默认 10，范围见 `backgroundRange`。
    public var backgroundFPS: Int
    /// 客户端所在显示器的刷新率，单位赫兹；0 表示不改。只在 `enabled` 为真时生效。
    public var displayHz: Int

    /// 后台帧数的范围。再低时每个周期只剩不到 0.45 毫秒，实际帧数降不下去；再高时省不了多少。
    public static let backgroundRange = 5...60
    /// 刷新率的上限，只用来挡住手工改出的极端值；实际能选的值由显示器决定。
    public static let displayRange = 0...1000

    /// 用各字段建一份设置。
    public init(enabled: Bool = false, backgroundFPS: Int = 10, displayHz: Int = 0) {
        self.enabled = enabled
        self.backgroundFPS = backgroundFPS
        self.displayHz = displayHz
    }

    /// 解码时缺失的键取默认值。
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let d = FramePacingSettings()
        enabled = try c.decodeIfPresent(Bool.self, forKey: .enabled) ?? d.enabled
        backgroundFPS = try c.decodeIfPresent(Int.self, forKey: .backgroundFPS) ?? d.backgroundFPS
        displayHz = try c.decodeIfPresent(Int.self, forKey: .displayHz) ?? d.displayHz
    }
}
