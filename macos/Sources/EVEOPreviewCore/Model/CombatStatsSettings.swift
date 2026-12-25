// SPDX-License-Identifier: GPL-3.0-or-later
//
// 战斗统计（缩略图上的 DPS 提示）的设置，对应 Windows 端的 model/combat_stats.rs。
// 属于配置方案，JSON 路径是 profiles[].combatStats。口径与显示规则见 docs/design-combat-stats.md。
// 与战斗提醒（combatAlert）互不影响：任何一个打开都会读游戏日志。取值范围由 ConfigValidator 夹取。

import Foundation

/// 战斗统计的设置。功能默认关闭。
public struct CombatStatsSettings: Sendable, Equatable, Codable {
    /// 统计时长的范围，单位是秒。
    public static let windowRange: ClosedRange<Double> = 5...60
    /// 文字大小的范围，单位是点。
    public static let fontSizeRange: ClosedRange<Double> = 8...18

    /// 是否在缩略图上显示战斗统计，默认 false。
    public var enabled: Bool
    /// 是否显示 DPS，默认 true。
    public var showDPS: Bool
    /// 是否显示单发伤害 α（统计时长内最大的一次命中），默认 true。
    public var showSingleHit: Bool
    /// 是否显示那次命中的武器图标，默认 true。
    public var showWeaponIcon: Bool
    /// 是否显示受到与输出的远程维修，默认 false。
    public var showRepairs: Bool
    /// 统计时长，单位是秒，默认 10，范围 5～60。
    public var windowSeconds: Double
    /// 文字大小，默认 11，范围 8～18。放不下时渲染端会临时缩小。
    public var fontSize: Double

    /// 用各字段建设置，默认值见各属性。
    public init(enabled: Bool = false, showDPS: Bool = true, showSingleHit: Bool = true,
                showWeaponIcon: Bool = true, showRepairs: Bool = false,
                windowSeconds: Double = 10, fontSize: Double = 11) {
        self.enabled = enabled
        self.showDPS = showDPS
        self.showSingleHit = showSingleHit
        self.showWeaponIcon = showWeaponIcon
        self.showRepairs = showRepairs
        self.windowSeconds = windowSeconds
        self.fontSize = fontSize
    }

    /// 解码时缺失的键取默认值。
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let d = CombatStatsSettings()
        enabled = try c.decodeIfPresent(Bool.self, forKey: .enabled) ?? d.enabled
        showDPS = try c.decodeIfPresent(Bool.self, forKey: .showDPS) ?? d.showDPS
        showSingleHit = try c.decodeIfPresent(Bool.self, forKey: .showSingleHit) ?? d.showSingleHit
        showWeaponIcon = try c.decodeIfPresent(Bool.self, forKey: .showWeaponIcon) ?? d.showWeaponIcon
        showRepairs = try c.decodeIfPresent(Bool.self, forKey: .showRepairs) ?? d.showRepairs
        windowSeconds = try c.decodeIfPresent(Double.self, forKey: .windowSeconds) ?? d.windowSeconds
        fontSize = try c.decodeIfPresent(Double.self, forKey: .fontSize) ?? d.fontSize
    }
}
