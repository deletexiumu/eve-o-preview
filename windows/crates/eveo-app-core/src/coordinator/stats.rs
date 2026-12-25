// SPDX-License-Identifier: GPL-3.0-or-later
//
// 协调器的战斗统计部分（缩略图上的 DPS 提示，docs/design-combat-stats.md 第 5 节），
// 对应 macOS 的 AppCoordinator+CombatStats.swift：
// - combat_samples：跟踪服务读到的样本记进对应角色的滑动窗口。空闲转战斗时立即刷新，之后每秒刷新一次。
// - refresh_combat_stats：由各角色的快照得出每个缩略图的显示模型，与上次不同才发 ApplyCombatStats。
// - preview_combat_stats：「预览统计」，全部缩略图显示几秒示例数据，不要求功能已打开。
// 统计不经过规划器：数字每秒都在变，走规划会让整个布局跟着重算。没有战斗也没有预览时不安排刷新，空闲没有开销。

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use eveo_core::combat_log::present::{self, CombatStatsDisplay};
use eveo_core::combat_log::sample::CombatSampleBatch;
use eveo_core::combat_log::stats::CombatStatsTracker;
use eveo_core::combat_log::weapons::WeaponTable;
use eveo_core::model::WindowId;

use super::Coordinator;
use crate::event::Effect;

/// 有数据时两次刷新的间隔（秒）。
const REFRESH_INTERVAL: f64 = 1.0;
/// 「预览统计」显示多久（秒）。
const PREVIEW_DURATION: f64 = 6.0;

/// 武器名到图标的数据，由 SDE 生成；第一次要归类时才解析。
static WEAPONS: LazyLock<WeaponTable> =
    LazyLock::new(|| WeaponTable::from_json(include_str!("../../../../../shared/static/eve-weapons.json")));

/// 战斗统计的会话状态，不持久化。
#[derive(Debug, Default)]
pub(super) struct CombatStatsState {
    /// 每个角色的滑动窗口，键是日志里的收听者；空闲的在刷新时删掉。
    trackers: BTreeMap<String, CombatStatsTracker>,
    /// 预览到什么时刻为止。
    preview_until: Option<f64>,
    /// 下次刷新的时刻；`None` 表示不需要刷新。
    next_refresh: Option<f64>,
    /// 最近一次发出的显示内容，没变时不再发。
    applied: HashMap<WindowId, CombatStatsDisplay>,
}

impl Coordinator {
    /// 是否该送 `Event::CombatStatsTick` 了，由应用的定时器询问。
    pub fn combat_stats_due(&self, now: f64) -> bool {
        self.stats.next_refresh.is_some_and(|at| now >= at)
    }

    /// 一批样本：按到达时刻记进各角色的滑动窗口。
    pub(super) fn combat_samples(&mut self, batches: Vec<CombatSampleBatch>) {
        let settings = &self.profile().combat_stats;
        // 功能关着（例如只开了战斗提醒）时不记，迟到的样本也不生效。
        if !settings.enabled {
            return;
        }
        let window = settings.window_seconds;
        let now = self.now;
        for batch in batches {
            self.stats
                .trackers
                .entry(batch.character)
                .or_default()
                .record(batch.samples, now, window);
        }
        // 第一批样本立即显示；已经在按秒刷新时等下一次，数字不至于跳得看不清。
        if self.stats.next_refresh.is_none() {
            self.refresh_combat_stats();
        }
    }

    /// 「预览统计」：全部缩略图显示示例数据，再按一次重新计时。
    pub(super) fn preview_combat_stats(&mut self) {
        self.stats.preview_until = Some(self.now + PREVIEW_DURATION);
        self.refresh_combat_stats();
    }

    /// 重新得出每个缩略图的显示内容，变了才发效果，并安排下次刷新。
    /// 在样本到达、到点与配置变化时调用。
    pub(super) fn refresh_combat_stats(&mut self) {
        let now = self.now;
        let settings = self.profile().combat_stats.clone();
        // 预览期满后回到真实数据。
        self.stats.preview_until = self.stats.preview_until.filter(|&until| now < until);
        if settings.enabled {
            self.stats.trackers.retain(|_, tracker| {
                tracker.prune(now, settings.window_seconds);
                !tracker.is_idle(now, settings.window_seconds)
            });
        } else {
            self.stats.trackers.clear();
        }

        let classify = |weapon: &str| WEAPONS.classify(weapon);
        let mut next = HashMap::new();
        if self.stats.preview_until.is_some() {
            // 预览按当前的开关与字号画，所见即所得；登录界面的客户端也显示。
            if let Some(display) = present::display(&present::sample_snapshot(), &settings, classify) {
                next.extend(
                    self.registry
                        .clients()
                        .iter()
                        .map(|client| (client.id, display.clone())),
                );
            }
        } else {
            for (character, tracker) in &self.stats.trackers {
                let snapshot = tracker.snapshot(now, settings.window_seconds);
                if let Some(display) = present::display(&snapshot, &settings, classify) {
                    next.extend(
                        self.clients_for_character(character)
                            .into_iter()
                            .map(|id| (id, display.clone())),
                    );
                }
            }
        }
        if next != self.stats.applied {
            self.stats.applied = next.clone();
            self.effects.push(Effect::ApplyCombatStats(next));
        }
        let active = self.stats.preview_until.is_some() || !self.stats.trackers.is_empty();
        self.stats.next_refresh = active.then_some(now + REFRESH_INTERVAL);
    }
}
