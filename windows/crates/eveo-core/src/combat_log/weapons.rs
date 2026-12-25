// SPDX-License-Identifier: GPL-3.0-or-later
//
// 武器名到图标的归类（docs/design-combat-stats.md 第 6 节），对应 macOS 的 WeaponClassifier.swift。
// 先查 shared/static/eve-weapons.json（由 SDE 生成，8 种语言的炮台、弹药与无人机名），
// 查不到时按英文与中文的关键词猜，再不行用通用图标。不联网，也不用官方的物品图。

//! 武器名的归类。

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;

use super::glyphs::CombatGlyph;

/// 认识的数据文件格式版本。
const CURRENT_FORMAT: u32 = 1;

/// 关键词，按顺序比较，先中先得。顺序有讲究：
/// - 立体炸弹（smartbomb）要排在炸弹（bomb）前面；法文、西班牙文的立体炸弹名里也含 bomb，一并列出；
/// - 中文的混合炮有「疾速加农炮」「阳极中子加农炮」等叫法，要排在射弹炮前面。
const KEYWORDS: [(CombatGlyph, &[&str]); 7] = [
    (
        CombatGlyph::Smartbomb,
        &[
            "smartbomb",
            "立体炸弹",
            "bombe de proximité",
            "bombe intelligente",
            "bomba inteligente",
            "microbomb",
            "micro degenerative",
            "micro rudimentary",
        ],
    ),
    (
        CombatGlyph::Missile,
        &["missile", "rocket", "torpedo", "bomb", "导弹", "鱼雷", "火箭"],
    ),
    (CombatGlyph::Energy, &["laser", "激光"]),
    (
        CombatGlyph::Hybrid,
        &[
            "blaster",
            "railgun",
            "磁轨",
            "疝气",
            "疾速",
            "飞速",
            "中子加农",
            "电子加农",
            "离子加农",
            "相位加农",
        ],
    ),
    (
        CombatGlyph::Projectile,
        &["autocannon", "artillery", "howitzer", "加农", "火炮", "榴弹"],
    ),
    (CombatGlyph::Entropic, &["disintegrator", "熵能"]),
    (CombatGlyph::Vorton, &["vorton", "电弧弦"]),
];

/// 数据文件的结构。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    /// 格式版本。
    format: u32,
    /// SDE 版本；0 表示还没有生成过的占位文件。
    #[serde(default)]
    sde_build: i64,
    /// 类别名 → 物品名（各语言混在一起）。
    #[serde(default)]
    classes: BTreeMap<String, Vec<String>>,
}

/// 名称到类别的表。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WeaponTable {
    /// 小写的物品名 → 图标。
    entries: HashMap<String, CombatGlyph>,
    /// 数据来自哪个 SDE 版本。
    pub sde_build: i64,
}

impl WeaponTable {
    /// 读数据文件。内容损坏或格式不认识时得到空表，归类退回关键词。
    pub fn from_json(text: &str) -> Self {
        match serde_json::from_str::<File>(text) {
            Ok(file) if file.format == CURRENT_FORMAT => Self::new(file.classes, file.sde_build),
            _ => Self::default(),
        }
    }

    /// 由「类别名 → 物品名」建表；不认识的类别名忽略。
    pub fn new(classes: BTreeMap<String, Vec<String>>, sde_build: i64) -> Self {
        let mut entries = HashMap::new();
        for (class, names) in classes {
            if let Some(glyph) = CombatGlyph::from_name(&class) {
                entries.extend(names.iter().map(|name| (normalized(name), glyph)));
            }
        }
        Self { entries, sde_build }
    }

    /// 表里的名称与类别，供数据自检。
    pub fn entries(&self) -> impl Iterator<Item = (&str, CombatGlyph)> {
        self.entries.iter().map(|(name, glyph)| (name.as_str(), *glyph))
    }

    /// 一个武器名的图标：先查表，再按关键词，都不行时是通用图标。
    pub fn classify(&self, weapon: &str) -> CombatGlyph {
        let name = normalized(weapon);
        self.entries
            .get(&name)
            .copied()
            .or_else(|| by_keyword(&name))
            .unwrap_or(CombatGlyph::Other)
    }
}

/// 按关键词归类；`name` 应是小写。没有匹配的关键词时返回 `None`。
pub fn by_keyword(name: &str) -> Option<CombatGlyph> {
    KEYWORDS
        .iter()
        .find(|(_, words)| words.iter().any(|word| name.contains(word)))
        .map(|(glyph, _)| *glyph)
}

/// 比较用的写法：去掉首尾空白，转小写；不换行空格（SDE 的法文、西班牙文名里有）换成普通空格。
fn normalized(name: &str) -> String {
    name.trim().to_lowercase().replace('\u{a0}', " ")
}
