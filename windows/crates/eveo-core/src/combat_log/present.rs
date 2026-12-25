// SPDX-License-Identifier: GPL-3.0-or-later
//
// 战斗统计的显示模型（docs/design-combat-stats.md 第 4 节），对应 macOS 的 CombatStatsPresenter.swift。
// 由快照与设置得出缩略图左下角要画的各行：行的取舍、段的顺序、数字写法与颜色都在这里定，两端的渲染只管画。
// 标签只给出是哪一个（CombatStatsLabel），文字由渲染端按界面语言取，这里不依赖文案。

//! 战斗统计的显示模型。

use super::glyphs::CombatGlyph;
use super::stats::{CombatStatsSnapshot, DamageStat, RepairStat};
use crate::model::CombatStatsSettings;

/// 受到伤害的颜色。
pub const INCOMING_COLOR: &str = "#FF7B72";
/// 输出伤害的颜色。
pub const OUTGOING_COLOR: &str = "#56D364";
/// 护盾维修的颜色。
pub const SHIELD_COLOR: &str = "#58A6FF";
/// 装甲维修的颜色。
pub const ARMOR_COLOR: &str = "#F0A03C";
/// 结构维修的颜色。
pub const HULL_COLOR: &str = "#E6E6E6";
/// 放不下时文字最小缩到多大（DIP）。
pub const MINIMUM_FONT_SIZE: f64 = 8.0;

/// 一行开头的标签。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CombatStatsLabel {
    /// 承伤 DPS。
    IncomingDps,
    /// 输出 DPS。
    OutgoingDps,
    /// 受到的伤害（不显示 DPS、只显示单发时）。
    Incoming,
    /// 输出的伤害（同上）。
    Outgoing,
    /// 受到的维修。
    RepairIn,
    /// 输出的维修。
    RepairOut,
}

/// 一行里标签之后的一段。颜色是 `#RRGGBB`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CombatStatsSegment {
    /// 文字。
    Text {
        /// 内容。
        text: String,
        /// 颜色。
        color: &'static str,
    },
    /// 图标。
    Glyph {
        /// 哪个图标。
        glyph: CombatGlyph,
        /// 颜色。
        color: &'static str,
    },
}

/// 一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CombatStatsLine {
    /// 标签。
    pub label: CombatStatsLabel,
    /// 标签的颜色。
    pub color: &'static str,
    /// 标签之后的各段。
    pub segments: Vec<CombatStatsSegment>,
}

/// 一个缩略图上要画的全部统计，至少有一行。
#[derive(Debug, Clone, PartialEq)]
pub struct CombatStatsDisplay {
    /// 各行，从上到下。
    pub lines: Vec<CombatStatsLine>,
    /// 设置的文字大小（DIP）。
    pub font_size: f64,
}

/// 由快照与设置得出显示模型；没有任何行时返回 `None`。`classify` 把武器名换成图标。
pub fn display(
    snapshot: &CombatStatsSnapshot,
    settings: &CombatStatsSettings,
    classify: impl Fn(&str) -> CombatGlyph,
) -> Option<CombatStatsDisplay> {
    use CombatStatsLabel as Label;
    let mut lines = Vec::new();
    // 行的顺序固定：承伤、输出、受到的维修、输出的维修；没有数据的行不占位。
    let damage_rows = [
        (
            &snapshot.incoming,
            INCOMING_COLOR,
            Label::IncomingDps,
            Label::Incoming,
        ),
        (
            &snapshot.outgoing,
            OUTGOING_COLOR,
            Label::OutgoingDps,
            Label::Outgoing,
        ),
    ];
    for (stat, color, with_dps, without_dps) in damage_rows {
        // 两个数字都关掉时整行不显示：单独一个图标没有意义。
        let Some(stat) = stat
            .as_ref()
            .filter(|_| settings.show_dps || settings.show_single_hit)
        else {
            continue;
        };
        lines.push(CombatStatsLine {
            label: if settings.show_dps { with_dps } else { without_dps },
            color,
            segments: damage_segments(stat, color, settings, &classify),
        });
    }
    if settings.show_repairs {
        let repair_rows = [
            (&snapshot.repairs_in, INCOMING_COLOR, Label::RepairIn),
            (&snapshot.repairs_out, OUTGOING_COLOR, Label::RepairOut),
        ];
        for (stat, color, label) in repair_rows {
            if let Some(stat) = stat {
                lines.push(CombatStatsLine {
                    label,
                    color,
                    segments: repair_segments(stat),
                });
            }
        }
    }
    (!lines.is_empty()).then_some(CombatStatsDisplay {
        lines,
        font_size: settings.font_size,
    })
}

/// 伤害行的各段：DPS、单发、武器图标，按开关取舍。
fn damage_segments(
    stat: &DamageStat,
    color: &'static str,
    settings: &CombatStatsSettings,
    classify: &impl Fn(&str) -> CombatGlyph,
) -> Vec<CombatStatsSegment> {
    let mut segments = Vec::new();
    if settings.show_dps {
        segments.push(CombatStatsSegment::Text {
            text: compact(stat.dps),
            color,
        });
    }
    if settings.show_single_hit {
        segments.push(CombatStatsSegment::Text {
            text: format!("α {}", compact(stat.max_hit)),
            color,
        });
    }
    // 日志没写武器（NPC 炮台）时不画图标，不猜。
    if let Some(weapon) = stat.weapon.as_deref().filter(|_| settings.show_weapon_icon) {
        segments.push(CombatStatsSegment::Glyph {
            glyph: classify(weapon),
            color,
        });
    }
    segments
}

/// 维修行的各段：护盾、装甲、结构，每层一个图标加一个数字，用这一层的颜色。
fn repair_segments(stat: &RepairStat) -> Vec<CombatStatsSegment> {
    [
        (stat.shield, CombatGlyph::Shield, SHIELD_COLOR),
        (stat.armor, CombatGlyph::Armor, ARMOR_COLOR),
        (stat.hull, CombatGlyph::Hull, HULL_COLOR),
    ]
    .into_iter()
    .filter_map(|(value, glyph, color)| value.map(|v| (v, glyph, color)))
    .flat_map(|(value, glyph, color)| {
        [
            CombatStatsSegment::Glyph { glyph, color },
            CombatStatsSegment::Text {
                text: compact(value),
                color,
            },
        ]
    })
    .collect()
}

/// 数字的紧凑写法：不到一万原样，之后用 k 与 M，一位小数。全用整数运算，两端结果一致。
pub fn compact(value: i64) -> String {
    let tenths = |unit: i64| {
        // 以「0.1 个单位」为单位四舍五入。
        let t = value.saturating_add(unit / 20) / (unit / 10);
        format!("{}.{}", t / 10, t % 10)
    };
    if value < 10_000 {
        value.to_string()
    } else if value < 999_950 {
        format!("{}k", tenths(1_000))
    } else {
        format!("{}M", tenths(1_000_000))
    }
}

/// 量宽度时代替一个数字的写法：数字全换成 0，不足四位的补足四位；带小数点的（`12.3k`）只换不补。
///
/// 数字每秒都在变。按实际内容决定标签长短与字号的话，宽度在临界处时整块会来回跳；按预留的宽度决定就只看缩略图大小。
pub fn reserved(text: &str) -> String {
    let mut out: String = text
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    if !out.contains('.') {
        let digits = out.chars().filter(|&c| c == '0').count();
        out.push_str(&"0".repeat(RESERVED_DIGITS.saturating_sub(digits)));
    }
    out
}

/// 窄缩略图上怎么放下最宽的一行，返回（是否换用短标签，文字大小）。
///
/// `full` 与 `short` 是按 `font_size` 排版、数字按 [`reserved`] 预留时最宽一行的宽度（完整标签、短标签），`available` 是可用宽度，单位相同。
/// 依次尝试：完整标签、短标签、等比缩小（按 0.5 向下取整，不低于 8；设置本来就更小时不放大）。还放不下就由渲染端裁掉。
pub fn fit(full: f64, short: f64, available: f64, font_size: f64) -> (bool, f64) {
    if full <= available {
        return (false, font_size);
    }
    if short <= available || short <= 0.0 {
        return (true, font_size);
    }
    let shrunk = (font_size * available.max(0.0) / short * 2.0).floor() / 2.0;
    (true, shrunk.max(MINIMUM_FONT_SIZE).min(font_size))
}

/// 量宽度时每个数字至少按这么多位预留：绝大多数伤害与 DPS 不超过四位。
const RESERVED_DIGITS: usize = 4;

/// 「预览统计」用的示例快照：四行都有数据，α 与图标也都能看到。
pub fn sample_snapshot() -> CombatStatsSnapshot {
    CombatStatsSnapshot {
        incoming: Some(DamageStat {
            dps: 386,
            max_hit: 1_204,
            weapon: Some("Scourge Heavy Missile".into()),
        }),
        outgoing: Some(DamageStat {
            dps: 512,
            max_hit: 448,
            weapon: Some("Mega Pulse Laser II".into()),
        }),
        repairs_in: Some(RepairStat {
            shield: Some(125),
            armor: Some(96),
            hull: None,
        }),
        repairs_out: Some(RepairStat {
            shield: None,
            armor: Some(112),
            hull: Some(40),
        }),
    }
}
