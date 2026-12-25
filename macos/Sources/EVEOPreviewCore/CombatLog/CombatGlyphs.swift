// SPDX-License-Identifier: GPL-3.0-or-later
//
// 战斗统计的图标（docs/design-combat-stats.md 第 6 节），对应 Windows 端的 combat_log/glyphs.rs。
// 图标是自己画的简单图形，不用官方的物品图：画在 12×12 的格子里，原点在左上角、y 轴向下，由渲染端缩放到文字大小。
// 几何的基准是 shared/fixtures/combat-stats/glyphs.json，两端的一致性测试逐个比对，改图形时三处一起改。

import Foundation

/// 图标：前 9 个是武器类别，后 3 个是维修的层。原始值是数据文件与用例里的名字。
public enum CombatGlyph: String, Sendable, CaseIterable {
    /// 能量炮台（激光）。
    case energy
    /// 混合炮台（疝气炮、磁轨炮）。
    case hybrid
    /// 射弹炮台（自动加农炮、火炮）。
    case projectile
    /// 导弹、火箭、鱼雷与炸弹。
    case missile
    /// 无人机与铁骑舰载机。
    case drone
    /// 立体炸弹。
    case smartbomb
    /// 熵能解离器（三神裔）。
    case entropic
    /// 涡流投射器（伊甸联合）。
    case vorton
    /// 有名字但分不出类别的武器。
    case other
    /// 护盾。
    case shield
    /// 装甲。
    case armor
    /// 结构。
    case hull
}

/// 格子里的一个点。
public struct GlyphPoint: Sendable, Equatable {
    /// 横坐标，向右。
    public var x: Double
    /// 纵坐标，向下。
    public var y: Double

    /// 用坐标建一个点。
    public init(_ x: Double, _ y: Double) {
        self.x = x
        self.y = y
    }
}

/// 图形的一个图元，坐标是格子单位。
public enum GlyphShape: Sendable, Equatable {
    /// 折线，线宽 `CombatGlyph.stroke`；首尾两点相同时是闭合的。
    case line([GlyphPoint])
    /// 填充的多边形。
    case poly([GlyphPoint])
    /// 圆环：圆心与半径，线宽 `CombatGlyph.stroke`。
    case ring(GlyphPoint, radius: Double)
    /// 实心圆：圆心与半径。
    case dot(GlyphPoint, radius: Double)
}

extension CombatGlyph {
    /// 格子的边长。
    public static let grid: Double = 12
    /// 折线与圆环的线宽（格子单位）。
    public static let stroke: Double = 1.2

    /// 图形，按画的顺序。
    public var shapes: [GlyphShape] {
        switch self {
        // 一束光打在目标上，末端是四角星。
        case .energy:
            return [
                .line([GlyphPoint(1, 6), GlyphPoint(7.5, 6)]),
                .poly([GlyphPoint(9, 2.5), GlyphPoint(10, 5), GlyphPoint(12, 6), GlyphPoint(10, 7),
                       GlyphPoint(9, 9.5), GlyphPoint(8, 7), GlyphPoint(6.5, 6), GlyphPoint(8, 5)]),
            ]
        // 两条导轨夹着一颗弹丸。
        case .hybrid:
            return [
                .line([GlyphPoint(1, 3.5), GlyphPoint(11, 3.5)]),
                .line([GlyphPoint(1, 8.5), GlyphPoint(11, 8.5)]),
                .dot(GlyphPoint(6, 6), radius: 1.3),
            ]
        // 一发炮弹，弹头朝右。
        case .projectile:
            return [
                .poly([GlyphPoint(1, 4), GlyphPoint(7, 4), GlyphPoint(11, 6), GlyphPoint(7, 8),
                       GlyphPoint(1, 8)]),
            ]
        // 斜着飞的导弹与尾焰。
        case .missile:
            return [
                .poly([GlyphPoint(10.5, 1.5), GlyphPoint(10, 5), GlyphPoint(5.5, 9.5), GlyphPoint(2.5, 6.5),
                       GlyphPoint(7, 2)]),
                .line([GlyphPoint(3.5, 8.5), GlyphPoint(1, 11)]),
            ]
        // 机身与四个旋翼。
        case .drone:
            return [
                .poly([GlyphPoint(6, 2.5), GlyphPoint(9.5, 6), GlyphPoint(6, 9.5), GlyphPoint(2.5, 6)]),
                .dot(GlyphPoint(1.8, 1.8), radius: 1.2),
                .dot(GlyphPoint(10.2, 1.8), radius: 1.2),
                .dot(GlyphPoint(1.8, 10.2), radius: 1.2),
                .dot(GlyphPoint(10.2, 10.2), radius: 1.2),
            ]
        // 以自身为中心的冲击波。
        case .smartbomb:
            return [
                .ring(GlyphPoint(6, 6), radius: 4.8),
                .dot(GlyphPoint(6, 6), radius: 2),
            ]
        // 三角形，取三神裔的标志形状。
        case .entropic:
            return [
                .line([GlyphPoint(6, 1.5), GlyphPoint(11, 10.5), GlyphPoint(1, 10.5), GlyphPoint(6, 1.5)]),
            ]
        // 闪电。
        case .vorton:
            return [
                .line([GlyphPoint(7.5, 1), GlyphPoint(3.5, 6.5), GlyphPoint(7.5, 6.5), GlyphPoint(4.5, 11)]),
            ]
        // 准星。
        case .other:
            return [
                .ring(GlyphPoint(6, 6), radius: 3.6),
                .line([GlyphPoint(6, 0.5), GlyphPoint(6, 3.5)]),
                .line([GlyphPoint(6, 8.5), GlyphPoint(6, 11.5)]),
                .line([GlyphPoint(0.5, 6), GlyphPoint(3.5, 6)]),
                .line([GlyphPoint(8.5, 6), GlyphPoint(11.5, 6)]),
            ]
        // 盾牌的轮廓。
        case .shield:
            return [
                .line([GlyphPoint(1.5, 2), GlyphPoint(10.5, 2), GlyphPoint(10.5, 6.5), GlyphPoint(6, 11),
                       GlyphPoint(1.5, 6.5), GlyphPoint(1.5, 2)]),
            ]
        // 实心的六角装甲板。
        case .armor:
            return [
                .poly([GlyphPoint(6, 1), GlyphPoint(10.5, 3.5), GlyphPoint(10.5, 8.5), GlyphPoint(6, 11),
                       GlyphPoint(1.5, 8.5), GlyphPoint(1.5, 3.5)]),
            ]
        // 带横梁的方形骨架。
        case .hull:
            return [
                .line([GlyphPoint(2, 2), GlyphPoint(10, 2), GlyphPoint(10, 10), GlyphPoint(2, 10),
                       GlyphPoint(2, 2)]),
                .line([GlyphPoint(2, 6), GlyphPoint(10, 6)]),
            ]
        }
    }
}
