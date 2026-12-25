// SPDX-License-Identifier: GPL-3.0-or-later
//
// 战斗统计的图标（docs/design-combat-stats.md 第 6 节），对应 macOS 的 CombatGlyphs.swift。
// 图标是自己画的简单图形，不用官方的物品图：画在 12×12 的格子里，原点在左上角、y 轴向下，由渲染端缩放到文字大小。
// 几何的基准是 shared/fixtures/combat-stats/glyphs.json，两端的一致性测试逐个比对，改图形时三处一起改。

//! 战斗统计的图标。

/// 格子的边长。
pub const GRID: f32 = 12.0;
/// 折线与圆环的线宽（格子单位）。
pub const STROKE: f32 = 1.2;

/// 图标：前 9 个是武器类别，后 3 个是维修的层。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CombatGlyph {
    /// 能量炮台（激光）。
    Energy,
    /// 混合炮台（疝气炮、磁轨炮）。
    Hybrid,
    /// 射弹炮台（自动加农炮、火炮）。
    Projectile,
    /// 导弹、火箭、鱼雷与炸弹。
    Missile,
    /// 无人机与铁骑舰载机。
    Drone,
    /// 立体炸弹。
    Smartbomb,
    /// 熵能解离器（三神裔）。
    Entropic,
    /// 涡流投射器（伊甸联合）。
    Vorton,
    /// 有名字但分不出类别的武器。
    Other,
    /// 护盾。
    Shield,
    /// 装甲。
    Armor,
    /// 结构。
    Hull,
}

/// 图形的一个图元，坐标是格子单位。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GlyphShape {
    /// 折线，线宽 [`STROKE`]；首尾两点相同时是闭合的。
    Line(&'static [(f32, f32)]),
    /// 填充的多边形。
    Poly(&'static [(f32, f32)]),
    /// 圆环：圆心 x、y 与半径，线宽 [`STROKE`]。
    Ring(f32, f32, f32),
    /// 实心圆：圆心 x、y 与半径。
    Dot(f32, f32, f32),
}

impl CombatGlyph {
    /// 全部图标与它们在数据文件、用例里的名字。
    pub const ALL: [(CombatGlyph, &'static str); 12] = [
        (Self::Energy, "energy"),
        (Self::Hybrid, "hybrid"),
        (Self::Projectile, "projectile"),
        (Self::Missile, "missile"),
        (Self::Drone, "drone"),
        (Self::Smartbomb, "smartbomb"),
        (Self::Entropic, "entropic"),
        (Self::Vorton, "vorton"),
        (Self::Other, "other"),
        (Self::Shield, "shield"),
        (Self::Armor, "armor"),
        (Self::Hull, "hull"),
    ];

    /// 按名字取图标；不认识时返回 `None`。
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, n)| *n == name).map(|(g, _)| *g)
    }

    /// 图形，按画的顺序。
    pub fn shapes(self) -> &'static [GlyphShape] {
        use GlyphShape::{Dot, Line, Poly, Ring};
        match self {
            // 一束光打在目标上，末端是四角星。
            Self::Energy => &[
                Line(&[(1.0, 6.0), (7.5, 6.0)]),
                Poly(&[
                    (9.0, 2.5),
                    (10.0, 5.0),
                    (12.0, 6.0),
                    (10.0, 7.0),
                    (9.0, 9.5),
                    (8.0, 7.0),
                    (6.5, 6.0),
                    (8.0, 5.0),
                ]),
            ],
            // 两条导轨夹着一颗弹丸。
            Self::Hybrid => &[
                Line(&[(1.0, 3.5), (11.0, 3.5)]),
                Line(&[(1.0, 8.5), (11.0, 8.5)]),
                Dot(6.0, 6.0, 1.3),
            ],
            // 一发炮弹，弹头朝右。
            Self::Projectile => &[Poly(&[
                (1.0, 4.0),
                (7.0, 4.0),
                (11.0, 6.0),
                (7.0, 8.0),
                (1.0, 8.0),
            ])],
            // 斜着飞的导弹与尾焰。
            Self::Missile => &[
                Poly(&[(10.5, 1.5), (10.0, 5.0), (5.5, 9.5), (2.5, 6.5), (7.0, 2.0)]),
                Line(&[(3.5, 8.5), (1.0, 11.0)]),
            ],
            // 机身与四个旋翼。
            Self::Drone => &[
                Poly(&[(6.0, 2.5), (9.5, 6.0), (6.0, 9.5), (2.5, 6.0)]),
                Dot(1.8, 1.8, 1.2),
                Dot(10.2, 1.8, 1.2),
                Dot(1.8, 10.2, 1.2),
                Dot(10.2, 10.2, 1.2),
            ],
            // 以自身为中心的冲击波。
            Self::Smartbomb => &[Ring(6.0, 6.0, 4.8), Dot(6.0, 6.0, 2.0)],
            // 三角形，取三神裔的标志形状。
            Self::Entropic => &[Line(&[(6.0, 1.5), (11.0, 10.5), (1.0, 10.5), (6.0, 1.5)])],
            // 闪电。
            Self::Vorton => &[Line(&[(7.5, 1.0), (3.5, 6.5), (7.5, 6.5), (4.5, 11.0)])],
            // 准星。
            Self::Other => &[
                Ring(6.0, 6.0, 3.6),
                Line(&[(6.0, 0.5), (6.0, 3.5)]),
                Line(&[(6.0, 8.5), (6.0, 11.5)]),
                Line(&[(0.5, 6.0), (3.5, 6.0)]),
                Line(&[(8.5, 6.0), (11.5, 6.0)]),
            ],
            // 盾牌的轮廓。
            Self::Shield => &[Line(&[
                (1.5, 2.0),
                (10.5, 2.0),
                (10.5, 6.5),
                (6.0, 11.0),
                (1.5, 6.5),
                (1.5, 2.0),
            ])],
            // 实心的六角装甲板。
            Self::Armor => &[Poly(&[
                (6.0, 1.0),
                (10.5, 3.5),
                (10.5, 8.5),
                (6.0, 11.0),
                (1.5, 8.5),
                (1.5, 3.5),
            ])],
            // 带横梁的方形骨架。
            Self::Hull => &[
                Line(&[(2.0, 2.0), (10.0, 2.0), (10.0, 10.0), (2.0, 10.0), (2.0, 2.0)]),
                Line(&[(2.0, 6.0), (10.0, 6.0)]),
            ],
        }
    }
}
