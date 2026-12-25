// SPDX-License-Identifier: GPL-3.0-or-later
//
// 由一行游戏日志得出一条战斗统计的样本（docs/design-combat-stats.md 第 2 节），对应 macOS 的 CombatSample.swift。
// - 伤害：方向与数字沿用 parser 的归类，另外取出行尾的武器名。
// - 远程维修：两个方向的数字颜色相同（ffccff66），方向与护盾、装甲、结构只能按数字后面的短语判断（catalog）。
// - 数字为 0 的命中与维修、未命中、能量中和、认不出短语的维修行都不产生样本：宁可漏计，不误计。
// 提醒走的是 rules::events，与这里互不影响。

//! 战斗统计的样本。

use super::parser::{self, DIGIT_SEPARATORS};
use super::{CombatLineKind, catalog};

/// 伤害或维修的方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CombatDirection {
    /// 本角色受到。
    Incoming,
    /// 本角色输出。
    Outgoing,
}

/// 远程维修作用的层。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RepairLayer {
    /// 护盾。
    Shield,
    /// 装甲。
    Armor,
    /// 结构。
    Hull,
}

/// 样本的种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CombatSampleKind {
    /// 伤害。
    Damage,
    /// 远程维修，关联值是哪一层。
    Repair(RepairLayer),
}

/// 一条样本：一次命中或一次维修。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CombatSample {
    /// 方向。
    pub direction: CombatDirection,
    /// 种类。
    pub kind: CombatSampleKind,
    /// 数字，总是大于 0。
    pub amount: i64,
    /// 武器名（弹药、炮台或无人机的名字，按客户端语言）；维修与没写武器的行为 `None`。
    pub weapon: Option<String>,
}

/// 一个角色在一次读取里得到的样本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CombatSampleBatch {
    /// 日志文件头里的收听者（角色名）。
    pub character: String,
    /// 样本，按日志里的顺序。
    pub samples: Vec<CombatSample>,
}

/// 解析一行。不产生样本的行返回 `None`。
pub fn sample(line: &str) -> Option<CombatSample> {
    let parts = parser::split(line)?;
    if parts.category != "combat" {
        return None;
    }
    let damage = |direction, amount: i64| {
        (amount > 0).then(|| CombatSample {
            direction,
            kind: CombatSampleKind::Damage,
            amount,
            weapon: weapon_name(&parts.body),
        })
    };
    match parser::classify_combat(&parts.body) {
        CombatLineKind::IncomingDamage(amount) => damage(CombatDirection::Incoming, amount),
        CombatLineKind::OutgoingDamage(amount) => damage(CombatDirection::Outgoing, amount),
        CombatLineKind::OtherCombat => repair(&parts.body),
        _ => None,
    }
}

/// 远程维修的行：颜色对、数字大于 0、数字后面是认识的短语时才算。
fn repair(body: &str) -> Option<CombatSample> {
    let lead = parser::leading_number(body)?;
    if lead.amount <= 0 || lead.color.as_deref() != Some(catalog::REPAIR_COLOR) {
        return None;
    }
    let text = parser::plain_text(body).to_lowercase();
    // 中文的短语紧跟数字，英文等之间有空格，所以连空格一起去掉。
    let rest =
        text.trim_start_matches(|c: char| c.is_ascii_digit() || DIGIT_SEPARATORS.contains(&c) || c == ' ');
    let (_, direction, layer) = catalog::REPAIR_PHRASES
        .iter()
        .find(|(phrase, _, _)| rest.starts_with(phrase))?;
    Some(CombatSample {
        direction: *direction,
        kind: CombatSampleKind::Repair(*layer),
        amount: lead.amount,
        weapon: None,
    })
}

/// 取伤害行的武器名。行尾的形式是「…目标</b>… - 武器* - 命中质量」；NPC 炮台只有「 - 命中质量」。
///
/// 1. 只看最后一个 `</b>` 之后的部分：目标名里可能有「 - 」，它总在 `</b>` 之前。
/// 2. 按「 - 」切段，两段以上时第一段是武器；只有一段时，带星号或 `<localized hint>` 才是武器，否则是命中质量。
/// 3. 有 hint 时取它（英文名，最可靠），否则去掉名字末尾表示「已翻译」的星号。
fn weapon_name(body: &str) -> Option<String> {
    // to_ascii_lowercase 不改变字节数，位置可以直接用在原文上。
    let start = body.to_ascii_lowercase().rfind("</b>")? + "</b>".len();
    let tail = &body[start..];
    let hint = localized_hint(tail);
    let text = parser::plain_text(tail);
    let text = text.trim_start_matches(['-', ' ']);
    let segments: Vec<&str> = text
        .split(" - ")
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect();
    let first = *segments.first()?;
    if segments.len() == 1 && !first.ends_with('*') && hint.is_none() {
        return None;
    }
    let name = hint.unwrap_or_else(|| first.trim_end_matches('*').trim());
    (!name.is_empty()).then(|| name.to_owned())
}

/// 第一个 `<localized hint="…">` 里的英文名；没有或为空时返回 `None`。
fn localized_hint(markup: &str) -> Option<&str> {
    const OPEN: &str = "<localized hint=\"";
    let start = markup.to_ascii_lowercase().find(OPEN)? + OPEN.len();
    let end = start + markup[start..].find('"')?;
    let name = markup[start..end].trim_end_matches('*').trim();
    (!name.is_empty()).then_some(name)
}
