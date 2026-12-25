// SPDX-License-Identifier: GPL-3.0-or-later
//
// 战斗统计的事件序列用例：与战斗提醒共用日志跟踪而互不影响、按角色显示、每秒刷新、空闲停止、预览。

use eveo_core::combat_log::present::{CombatStatsDisplay, CombatStatsSegment};
use eveo_core::combat_log::sample::{CombatDirection, CombatSample, CombatSampleBatch, CombatSampleKind};
use eveo_core::combat_log::{CombatLineKind, CombatLogEvent};
use eveo_core::model::{AppConfig, WindowId};

use super::{config, screens, started, three_characters};
use crate::coordinator::Coordinator;
use crate::event::{Effect, Event};

/// 按两个开关给出配置：战斗提醒、战斗统计。
fn with(alert: bool, stats: bool) -> AppConfig {
    let mut config = config();
    if let Some(profile) = config.active_profile_mut() {
        profile.combat_alert.enabled = alert;
        profile.combat_stats.enabled = stats;
    }
    config
}

/// 一个角色输出一次伤害。
fn outgoing(character: &str, amount: i64) -> Event {
    Event::CombatSamples(vec![CombatSampleBatch {
        character: character.into(),
        samples: vec![CombatSample {
            direction: CombatDirection::Outgoing,
            kind: CombatSampleKind::Damage,
            amount,
            weapon: Some("Nova Rocket".into()),
        }],
    }])
}

/// 效果里最后一次的统计内容：（窗口编号，第一行的第一段文字），按窗口排序；没有这个效果时为 `None`。
fn shown(effects: &[Effect]) -> Option<Vec<(u64, String)>> {
    let first_text = |display: &CombatStatsDisplay| match &display.lines[0].segments[0] {
        CombatStatsSegment::Text { text, .. } => text.clone(),
        CombatStatsSegment::Glyph { .. } => "图标".to_owned(),
    };
    effects.iter().rev().find_map(|e| match e {
        Effect::ApplyCombatStats(map) => {
            let mut list: Vec<_> = map.iter().map(|(id, d)| (id.0, first_text(d))).collect();
            list.sort();
            Some(list)
        }
        _ => None,
    })
}

/// 效果里与日志跟踪有关的部分：开始为真，停止为假。
fn watching(effects: &[Effect]) -> Vec<bool> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::WatchGameLogs(_) => Some(true),
            Effect::StopGameLogs => Some(false),
            _ => None,
        })
        .collect()
}

/// 提醒与统计任何一个打开都跟踪日志；都关掉才停。
#[test]
fn log_followed_while_either_feature_is_on() {
    let mut coordinator = Coordinator::new(with(false, true), screens());
    assert_eq!(watching(&coordinator.handle(Event::Started, 1.0)), [true]);
    // 换成只开提醒、两个都开：跟踪的要求没变。
    for (at, next) in [(2.0, with(true, false)), (3.0, with(true, true))] {
        assert!(watching(&coordinator.handle(Event::ConfigEdited(next), at)).is_empty());
    }
    let effects = coordinator.handle(Event::ConfigEdited(with(false, false)), 4.0);
    assert_eq!(watching(&effects), [false]);
}

/// 关掉提醒而统计还开着：正在闪的提醒照样立即清掉，统计保留。
#[test]
fn turning_alert_off_keeps_stats() {
    let mut coordinator = started(with(true, true), three_characters());
    coordinator.handle(
        Event::CombatEvents(vec![CombatLogEvent {
            character: "Alpha".into(),
            kind: CombatLineKind::IncomingDamage(50),
        }]),
        2.0,
    );
    coordinator.handle(outgoing("Alpha", 100), 2.0);
    assert!(coordinator.session.combat_alerts.contains_key(&WindowId(1)));
    let effects = coordinator.handle(Event::ConfigEdited(with(false, true)), 2.5);
    assert!(coordinator.session.combat_alerts.is_empty());
    // 统计内容没变，不重发。
    assert_eq!(shown(&effects), None);
}

/// 提醒原本就关着：「测试闪烁」期间打开统计或改别的设置，闪烁不提前停下。
#[test]
fn test_flash_survives_unrelated_changes() {
    let mut coordinator = started(with(false, false), three_characters());
    coordinator.handle(Event::TestCombatAlert, 2.0);
    coordinator.handle(Event::ConfigEdited(with(false, true)), 2.2);
    assert_eq!(coordinator.session.combat_alerts.len(), 3);
}

/// 第一批样本立即显示在对应角色上；之后等每秒一次的刷新；过了统计时长后清空并停止刷新。
#[test]
fn samples_show_refresh_and_expire() {
    let mut coordinator = started(with(false, true), three_characters());
    assert!(!coordinator.combat_stats_due(1_000.0));
    let effects = coordinator.handle(outgoing("bravo", 100), 2.0);
    assert_eq!(shown(&effects), Some(vec![(2, "10".into())]));
    // 半秒后的样本先记下，到点才变数字。
    assert_eq!(shown(&coordinator.handle(outgoing("bravo", 100), 2.5)), None);
    assert!(!coordinator.combat_stats_due(2.9));
    assert!(coordinator.combat_stats_due(3.0));
    let effects = coordinator.handle(Event::CombatStatsTick, 3.0);
    assert_eq!(shown(&effects), Some(vec![(2, "20".into())]));
    // 数字没变时不重发。
    assert_eq!(shown(&coordinator.handle(Event::CombatStatsTick, 4.0)), None);
    let effects = coordinator.handle(Event::CombatStatsTick, 12.5);
    assert_eq!(shown(&effects), Some(Vec::new()));
    assert!(!coordinator.combat_stats_due(1_000.0));
}

/// 统计更新不触发缩略图的重算。
#[test]
fn stats_do_not_replan() {
    let mut coordinator = started(with(false, true), three_characters());
    let effects = coordinator.handle(outgoing("Alpha", 100), 2.0);
    assert_eq!(effects.len(), 1);
}

/// 功能关着时样本不生效；关掉功能时清空已显示的内容。
#[test]
fn disabled_ignores_samples_and_clears() {
    let mut coordinator = started(with(true, false), three_characters());
    assert!(coordinator.handle(outgoing("Alpha", 100), 2.0).is_empty());
    coordinator.handle(Event::ConfigEdited(with(true, true)), 3.0);
    assert!(shown(&coordinator.handle(outgoing("Alpha", 100), 3.5)).is_some());
    let effects = coordinator.handle(Event::ConfigEdited(with(true, false)), 4.0);
    assert_eq!(shown(&effects), Some(Vec::new()));
}

/// 改显示的开关立即生效，不等下一次刷新。
#[test]
fn settings_apply_immediately() {
    let mut coordinator = started(with(false, true), three_characters());
    coordinator.handle(outgoing("Alpha", 100), 2.0);
    let mut next = with(false, true);
    if let Some(profile) = next.active_profile_mut() {
        profile.combat_stats.show_dps = false;
    }
    let effects = coordinator.handle(Event::ConfigEdited(next), 2.2);
    assert_eq!(shown(&effects), Some(vec![(1, "α 100".into())]));
}

/// 预览不要求功能打开，全部客户端都显示；到时清空，期间不影响真实数据的记录。
#[test]
fn preview_shows_on_every_client() {
    let mut coordinator = started(with(false, false), three_characters());
    let effects = coordinator.handle(Event::PreviewCombatStats, 2.0);
    assert_eq!(shown(&effects).map(|l| l.len()), Some(3));
    assert_eq!(shown(&coordinator.handle(Event::CombatStatsTick, 7.0)), None);
    let effects = coordinator.handle(Event::CombatStatsTick, 8.0);
    assert_eq!(shown(&effects), Some(Vec::new()));
    assert!(!coordinator.combat_stats_due(1_000.0));
}
