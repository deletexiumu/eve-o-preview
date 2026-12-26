// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「限制前后对比」的状态机（docs/design-fps-limit.md 3.2 节），与 macOS Core 的 LoadComparison.swift 行为相同，
// 共用用例在 shared/fixtures/load/。
//
// 先强制不限，等负载稳定后测 10 秒；再强制限制，等稳定后再测 10 秒；最后给出每个客户端与合计的前后平均值。

//! 限制前后对比的状态机。

use std::collections::{BTreeMap, BTreeSet};

use super::LoadSample;
use crate::model::Pid;

/// 生效后至少稳定多久，单位秒。
const SETTLE_SECONDS: f64 = 3.0;
/// 等校准收敛的上限：过了还没收敛也开始测。
const SETTLE_LIMIT: f64 = 20.0;
/// 每一段测多久。
const MEASURE_SECONDS: f64 = 10.0;
/// 状态多久没有生效就放弃。
const APPLY_TIMEOUT: f64 = 20.0;

/// 阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// 已取消限制，等负载稳定。
    SettleBefore,
    /// 测不限时的负载。
    Before,
    /// 已开始限制，等负载稳定。
    SettleAfter,
    /// 测限制时的负载。
    After,
}

/// 中止的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbortReason {
    /// 用户取消或离开了页面。
    Cancelled,
    /// 途中有客户端启动或退出。
    ClientsChanged,
    /// 途中切换了客户端：前台与后台的负载差别很大，比较没有意义。
    ActiveChanged,
    /// 限制一直没有生效（驱动写入失败）。
    NotApplied,
}

/// 推进一次的输入。
#[derive(Debug, Clone, Copy)]
pub struct Tick<'a> {
    /// 当前时刻（单调时钟秒数）。
    pub now: f64,
    /// 在线客户端的 PID。
    pub clients: &'a BTreeSet<Pid>,
    /// 正在使用的客户端。
    pub active: Option<Pid>,
    /// 本阶段要求的状态（不限或限制）是否已经生效。
    pub applied: bool,
    /// 限制的效果是否已经稳定；没有校准过程的平台恒为真。
    pub converged: bool,
    /// 过去一秒的样本。
    pub samples: &'a BTreeMap<Pid, LoadSample>,
}

/// 前后两个平均值。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pair {
    /// 不限时的平均值。
    pub before: LoadSample,
    /// 限制时的平均值。
    pub after: LoadSample,
}

/// 结果。
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// 每个客户端。
    pub clients: BTreeMap<Pid, Pair>,
    /// 全部客户端之和。
    pub total: Pair,
}

/// 推进之后的情况。
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// 还在进行。
    Running,
    /// 测完了。
    Finished(Outcome),
    /// 中止，没有结果。
    Aborted(AbortReason),
}

/// 一个客户端在两段里各自收到的样本。
#[derive(Debug, Clone, Default)]
struct Collected {
    before: Vec<LoadSample>,
    after: Vec<LoadSample>,
}

/// 对比的一次运行。
#[derive(Debug, Clone)]
pub struct LoadComparison {
    /// 当前阶段。
    phase: Phase,
    /// 开始时在线的客户端。
    clients: BTreeSet<Pid>,
    /// 开始时正在使用的客户端。
    active: Option<Pid>,
    /// 当前阶段的开始时刻。
    phase_started_at: f64,
    /// 稳定阶段里，状态生效的时刻。
    applied_at: Option<f64>,
    /// 收到的样本。
    collected: BTreeMap<Pid, Collected>,
}

impl LoadComparison {
    /// 从 `now` 开始对比这些客户端。
    pub fn new(now: f64, clients: BTreeSet<Pid>, active: Option<Pid>) -> Self {
        Self {
            phase: Phase::SettleBefore,
            clients,
            active,
            phase_started_at: now,
            applied_at: None,
            collected: BTreeMap::new(),
        }
    }

    /// 当前阶段。
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// 本阶段要求的状态：前两段强制不限，后两段强制限制。
    pub fn limit_override(&self) -> bool {
        matches!(self.phase, Phase::SettleAfter | Phase::After)
    }

    /// 完成的比例（0～1），供进度条使用。稳定阶段按最短时间估计，等待生效时停在该段的末尾。
    pub fn fraction(&self, now: f64) -> f64 {
        let elapsed = (now - self.phase_started_at).max(0.0);
        let half = SETTLE_SECONDS + MEASURE_SECONDS;
        let done = match self.phase {
            Phase::SettleBefore => elapsed.min(SETTLE_SECONDS),
            Phase::Before => SETTLE_SECONDS + elapsed.min(MEASURE_SECONDS),
            Phase::SettleAfter => half + elapsed.min(SETTLE_SECONDS),
            Phase::After => half + SETTLE_SECONDS + elapsed.min(MEASURE_SECONDS),
        };
        done / (2.0 * half)
    }

    /// 推进一次，每秒随样本调用。
    pub fn advance(&mut self, tick: &Tick<'_>) -> Progress {
        if *tick.clients != self.clients {
            return Progress::Aborted(AbortReason::ClientsChanged);
        }
        if tick.active != self.active {
            return Progress::Aborted(AbortReason::ActiveChanged);
        }
        match self.phase {
            Phase::SettleBefore | Phase::SettleAfter => self.settle(tick),
            Phase::Before | Phase::After => self.measure(tick),
        }
    }

    /// 稳定阶段：从状态生效时起算，够久并且已收敛（或等到上限）后进入测量。
    fn settle(&mut self, tick: &Tick<'_>) -> Progress {
        if !tick.applied {
            self.applied_at = None;
            return if tick.now - self.phase_started_at > APPLY_TIMEOUT {
                Progress::Aborted(AbortReason::NotApplied)
            } else {
                Progress::Running
            };
        }
        let elapsed = tick.now - *self.applied_at.get_or_insert(tick.now);
        if elapsed >= SETTLE_LIMIT || (elapsed >= SETTLE_SECONDS && tick.converged) {
            let next = if self.phase == Phase::SettleBefore {
                Phase::Before
            } else {
                Phase::After
            };
            self.enter(next, tick.now);
        }
        Progress::Running
    }

    /// 测量阶段：收集样本，时间到了换阶段或给出结果。
    fn measure(&mut self, tick: &Tick<'_>) -> Progress {
        for (pid, sample) in tick.samples {
            if !self.clients.contains(pid) {
                continue;
            }
            let collected = self.collected.entry(*pid).or_default();
            if self.phase == Phase::Before {
                collected.before.push(*sample);
            } else {
                collected.after.push(*sample);
            }
        }
        if tick.now - self.phase_started_at < MEASURE_SECONDS {
            return Progress::Running;
        }
        if self.phase == Phase::Before {
            self.enter(Phase::SettleAfter, tick.now);
            return Progress::Running;
        }
        Progress::Finished(self.outcome())
    }

    /// 换阶段。
    fn enter(&mut self, next: Phase, now: f64) {
        self.phase = next;
        self.phase_started_at = now;
        self.applied_at = None;
    }

    /// 两段都有样本的客户端各求平均，再求和。
    fn outcome(&self) -> Outcome {
        let clients: BTreeMap<Pid, Pair> = self
            .collected
            .iter()
            .filter_map(|(&pid, samples)| {
                let before = average(&samples.before)?;
                let after = average(&samples.after)?;
                Some((pid, Pair { before, after }))
            })
            .collect();
        let total = Pair {
            before: LoadSample::total(clients.values().map(|pair| &pair.before)),
            after: LoadSample::total(clients.values().map(|pair| &pair.after)),
        };
        Outcome { clients, total }
    }
}

/// 平均值。GPU 只在读到的样本里求平均；没有样本时返回 `None`。
fn average(samples: &[LoadSample]) -> Option<LoadSample> {
    let mean =
        |values: &[f64]| (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64);
    let cpu: Vec<f64> = samples.iter().map(|s| s.cpu).collect();
    let gpu: Vec<f64> = samples.iter().filter_map(|s| s.gpu).collect();
    let memory: Vec<f64> = samples.iter().map(|s| s.memory_bytes as f64).collect();
    Some(LoadSample {
        cpu: mean(&cpu)?,
        gpu: mean(&gpu),
        memory_bytes: mean(&memory)? as u64,
    })
}

/// 变化率，-0.4 表示降了四成。原来就接近 0（小于 0.5）时没有意义，返回 `None`。
pub fn change(before: Option<f64>, after: Option<f64>) -> Option<f64> {
    let (before, after) = before.zip(after)?;
    (before >= 0.5).then_some((after - before) / before)
}
