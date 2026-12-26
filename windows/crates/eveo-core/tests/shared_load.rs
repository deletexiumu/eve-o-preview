// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一致性测试：客户端负载与限制前后对比，用例在 shared/fixtures/load，与 macOS 共用（架构文档 5.4 节）。
// macOS 端的对应测试是 SharedLoadFixtureTests.swift。

//! 与 macOS 共用的客户端负载用例。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use eveo_core::load::{
    AbortReason, LoadComparison, LoadCounters, LoadMeter, LoadSample, Phase, Progress, Tick, change,
};
use serde::Deserialize;

/// cases.json 的顶层。
#[derive(Deserialize)]
struct File {
    comparison: Vec<ComparisonCase>,
    meter: Vec<MeterCase>,
    change: Vec<ChangeCase>,
}

/// 一个样本。
#[derive(Deserialize, Clone, Copy)]
struct Sample {
    cpu: f64,
    gpu: Option<f64>,
    memory: f64,
}

/// 前后两个平均值。
#[derive(Deserialize)]
struct PairCase {
    before: Sample,
    after: Sample,
}

/// 一次对比。
#[derive(Deserialize)]
struct ComparisonCase {
    name: String,
    clients: Vec<u32>,
    active: Option<u32>,
    segments: Vec<Segment>,
    phases: Vec<(u32, String)>,
    end: End,
}

/// 到 `until` 为止每秒的输入。
#[derive(Deserialize)]
struct Segment {
    until: u32,
    clients: Vec<u32>,
    active: Option<u32>,
    applied: bool,
    converged: bool,
    samples: BTreeMap<u32, Sample>,
}

/// 结局。
#[derive(Deserialize)]
struct End {
    at: u32,
    result: String,
    clients: Option<BTreeMap<u32, PairCase>>,
    total: Option<PairCase>,
}

/// 由累计值求占用。
#[derive(Deserialize)]
struct MeterCase {
    name: String,
    steps: Vec<Step>,
}

/// 一次读数与应得的占用。
#[derive(Deserialize)]
struct Step {
    at: f64,
    counters: BTreeMap<u32, Counters>,
    expected: BTreeMap<u32, Sample>,
}

/// 累计值。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Counters {
    cpu_seconds: f64,
    gpu_seconds: Option<f64>,
    memory: f64,
}

/// 变化率。
#[derive(Deserialize)]
struct ChangeCase {
    before: Option<f64>,
    after: Option<f64>,
    expected: Option<f64>,
}

/// 读用例文件。
fn load() -> File {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../shared/fixtures/load/cases.json");
    let bytes = std::fs::read(&path).expect("读用例文件");
    serde_json::from_slice(&bytes).expect("用例文件的结构")
}

/// 允许浮点误差地比较两个可选数。
fn close(left: Option<f64>, right: Option<f64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => (left - right).abs() < 0.000_001,
        (None, None) => true,
        _ => false,
    }
}

/// 比较样本。
fn check(actual: &LoadSample, expected: &Sample, name: &str) {
    assert!(
        close(Some(actual.cpu), Some(expected.cpu)),
        "{name}：cpu {}",
        actual.cpu
    );
    assert!(close(actual.gpu, expected.gpu), "{name}：gpu {:?}", actual.gpu);
    assert_eq!(actual.memory_bytes, expected.memory as u64, "{name}：memory");
}

/// 阶段在用例里的名字。
fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::SettleBefore => "settleBefore",
        Phase::Before => "before",
        Phase::SettleAfter => "settleAfter",
        Phase::After => "after",
    }
}

/// 中止原因在用例里的名字。
fn abort_name(reason: AbortReason) -> &'static str {
    match reason {
        AbortReason::Cancelled => "cancelled",
        AbortReason::ClientsChanged => "clientsChanged",
        AbortReason::ActiveChanged => "activeChanged",
        AbortReason::NotApplied => "notApplied",
    }
}

/// 对比的阶段、中止与平均值。
#[test]
fn comparison() {
    for case in load().comparison {
        let name = &case.name;
        let mut comparison = LoadComparison::new(0.0, case.clients.iter().copied().collect(), case.active);
        let mut phase = "";
        let mut second = 0;
        let progress = loop {
            second += 1;
            let segment = case
                .segments
                .iter()
                .find(|s| second <= s.until)
                .unwrap_or_else(|| panic!("{name}：没有结束"));
            let clients: BTreeSet<u32> = segment.clients.iter().copied().collect();
            let samples: BTreeMap<u32, LoadSample> = segment
                .samples
                .iter()
                .map(|(&pid, s)| {
                    let sample = LoadSample {
                        cpu: s.cpu,
                        gpu: s.gpu,
                        memory_bytes: s.memory as u64,
                    };
                    (pid, sample)
                })
                .collect();
            let progress = comparison.advance(&Tick {
                now: f64::from(second),
                clients: &clients,
                active: segment.active,
                applied: segment.applied,
                converged: segment.converged,
                samples: &samples,
            });
            if let Some((_, next)) = case.phases.iter().find(|(at, _)| *at == second) {
                phase = next;
            }
            if progress != Progress::Running {
                break progress;
            }
            assert_eq!(phase_name(comparison.phase()), phase, "{name}：第 {second} 秒");
            let limited = matches!(phase, "settleAfter" | "after");
            assert_eq!(comparison.limit_override(), limited, "{name}");
            let fraction = comparison.fraction(f64::from(second));
            assert!((0.0..=1.0).contains(&fraction), "{name}");
        };
        assert_eq!(second, case.end.at, "{name}：结束的时刻");
        match progress {
            Progress::Running => unreachable!(),
            Progress::Aborted(reason) => assert_eq!(abort_name(reason), case.end.result, "{name}"),
            Progress::Finished(outcome) => {
                assert_eq!(case.end.result, "finished", "{name}");
                let expected = case.end.clients.unwrap_or_default();
                assert_eq!(outcome.clients.len(), expected.len(), "{name}");
                for (pid, pair) in &expected {
                    check(&outcome.clients[pid].before, &pair.before, name);
                    check(&outcome.clients[pid].after, &pair.after, name);
                }
                let total = case.end.total.expect("合计");
                check(&outcome.total.before, &total.before, name);
                check(&outcome.total.after, &total.after, name);
            }
        }
    }
}

/// 由累计值求占用。
#[test]
fn meter() {
    for case in load().meter {
        let mut meter = LoadMeter::default();
        for step in case.steps {
            let counters = step
                .counters
                .iter()
                .map(|(&pid, c)| {
                    let counters = LoadCounters {
                        cpu_seconds: c.cpu_seconds,
                        gpu_seconds: c.gpu_seconds,
                        memory_bytes: c.memory as u64,
                    };
                    (pid, counters)
                })
                .collect();
            let actual = meter.sample(&counters, step.at);
            let name = format!("{}：时刻 {}", case.name, step.at);
            assert_eq!(actual.len(), step.expected.len(), "{name}");
            for (pid, expected) in &step.expected {
                check(&actual[pid], expected, &name);
            }
        }
    }
}

/// 变化率。
#[test]
fn change_rate() {
    for case in load().change {
        assert!(close(change(case.before, case.after), case.expected));
    }
}
