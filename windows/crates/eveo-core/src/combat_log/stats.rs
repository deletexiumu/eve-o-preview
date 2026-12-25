// SPDX-License-Identifier: GPL-3.0-or-later
//
// 战斗统计的计算（docs/design-combat-stats.md 第 3 节），对应 macOS 的 CombatStatsTracker.swift。
// 每个角色一个 tracker，记下统计时长内的样本，按需要给出一份快照：
// - DPS 与维修量是「时长内的总和 ÷ 时长」，除数固定。开战后数值逐步爬到真实水平，不会因为第一轮齐射而虚高；
//   停火后逐步下降，最后一发过了统计时长，这一行就消失。
// - 单发 α 是时长内最大的一次命中，武器取同一次命中的，数字与图标说的是同一发。
// 时间是调用方给的单调时钟秒数（样本到达的时刻），不用日志里的整秒 UTC 时间，与战斗提醒相同。

//! 战斗统计的滑动窗口。

use std::collections::VecDeque;

use super::sample::{CombatDirection, CombatSample, CombatSampleKind, RepairLayer};

/// 一个方向的伤害统计。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DamageStat {
    /// 每秒伤害，四舍五入。
    pub dps: i64,
    /// 统计时长内最大的一次命中。
    pub max_hit: i64,
    /// 那次命中的武器名；日志没写时为 `None`。
    pub weapon: Option<String>,
}

/// 一个方向的远程维修，每秒维修量；没有样本的层为 `None`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RepairStat {
    /// 护盾。
    pub shield: Option<i64>,
    /// 装甲。
    pub armor: Option<i64>,
    /// 结构。
    pub hull: Option<i64>,
}

/// 某一时刻的全部统计；没有样本的方向为 `None`。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CombatStatsSnapshot {
    /// 受到的伤害。
    pub incoming: Option<DamageStat>,
    /// 输出的伤害。
    pub outgoing: Option<DamageStat>,
    /// 受到的维修。
    pub repairs_in: Option<RepairStat>,
    /// 输出的维修。
    pub repairs_out: Option<RepairStat>,
}

/// 一个角色的滑动窗口。
#[derive(Debug, Clone, Default)]
pub struct CombatStatsTracker {
    /// 到达时刻与样本，按时间先后。
    entries: VecDeque<(f64, CombatSample)>,
}

impl CombatStatsTracker {
    /// 记下一批在 `now` 到达的样本，并删掉已经超出统计时长的。
    pub fn record(&mut self, samples: impl IntoIterator<Item = CombatSample>, now: f64, window: f64) {
        self.entries
            .extend(samples.into_iter().map(|sample| (now, sample)));
        self.prune(now, window);
    }

    /// 删掉已经超出统计时长的样本。时间不会倒退，过期的总在最前面。
    pub fn prune(&mut self, now: f64, window: f64) {
        while self.entries.front().is_some_and(|(at, _)| now - at >= window) {
            self.entries.pop_front();
        }
    }

    /// 统计时长内是否一条样本也没有。
    pub fn is_idle(&self, now: f64, window: f64) -> bool {
        self.live(now, window).next().is_none()
    }

    /// `now` 时刻的统计。
    pub fn snapshot(&self, now: f64, window: f64) -> CombatStatsSnapshot {
        CombatStatsSnapshot {
            incoming: self.damage(CombatDirection::Incoming, now, window),
            outgoing: self.damage(CombatDirection::Outgoing, now, window),
            repairs_in: self.repairs(CombatDirection::Incoming, now, window),
            repairs_out: self.repairs(CombatDirection::Outgoing, now, window),
        }
    }

    /// 统计时长内的样本。
    fn live(&self, now: f64, window: f64) -> impl Iterator<Item = &CombatSample> {
        self.entries
            .iter()
            .filter(move |(at, _)| now - at < window)
            .map(|(_, sample)| sample)
    }

    /// 一个方向的伤害。并列最大时取最晚的一次，武器随它。
    fn damage(&self, direction: CombatDirection, now: f64, window: f64) -> Option<DamageStat> {
        let mut total = 0i64;
        let mut best: Option<&CombatSample> = None;
        for sample in self.live(now, window) {
            if sample.direction != direction || sample.kind != CombatSampleKind::Damage {
                continue;
            }
            total = total.saturating_add(sample.amount);
            if best.is_none_or(|b| sample.amount >= b.amount) {
                best = Some(sample);
            }
        }
        best.map(|hit| DamageStat {
            dps: rate(total, window),
            max_hit: hit.amount,
            weapon: hit.weapon.clone(),
        })
    }

    /// 一个方向的维修，三层分别算；三层都没有时为 `None`。
    fn repairs(&self, direction: CombatDirection, now: f64, window: f64) -> Option<RepairStat> {
        let sum = |layer: RepairLayer| {
            self.live(now, window)
                .filter(|s| s.direction == direction && s.kind == CombatSampleKind::Repair(layer))
                .fold(None, |total: Option<i64>, s| {
                    Some(total.unwrap_or(0).saturating_add(s.amount))
                })
                .map(|total| rate(total, window))
        };
        let stat = RepairStat {
            shield: sum(RepairLayer::Shield),
            armor: sum(RepairLayer::Armor),
            hull: sum(RepairLayer::Hull),
        };
        (stat != RepairStat::default()).then_some(stat)
    }
}

/// 总和除以时长，四舍五入（0.5 远离零，与 Swift 的 rounded() 相同）。转换时超出范围的值夹到 i64 的边界。
fn rate(total: i64, window: f64) -> i64 {
    (total as f64 / window).round() as i64
}
