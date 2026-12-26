// SPDX-License-Identifier: GPL-3.0-or-later
//
// 客户端的负载样本与历史（docs/design-fps-limit.md 3.1 节），对应 macOS Core 的 LoadModels.swift。
// 平台层读出累计值（用了多少秒 CPU、多少秒 GPU），这里由两次累计值之差算出占用。
// 与 macOS 不同的是没有实际帧数：Windows 上不挂钩子读不到（见设计文档第 5 节）。
// 共用用例在 shared/fixtures/load/，对比的状态机在 comparison 子模块。

//! 客户端的 CPU、GPU 与内存占用，以及限制前后的对比。

mod comparison;

use std::collections::BTreeMap;

pub use comparison::{AbortReason, LoadComparison, Outcome, Pair, Phase, Progress, Tick, change};

use crate::model::Pid;

/// 平台层读出的一个进程的累计值。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LoadCounters {
    /// 累计用掉的 CPU 时间，单位秒，多个核心的相加。
    pub cpu_seconds: f64,
    /// 累计用掉的 GPU 时间，单位秒；系统不提供时为 `None`。
    pub gpu_seconds: Option<f64>,
    /// 当前占用的内存，单位字节。
    pub memory_bytes: u64,
}

/// 一个客户端在一段时间内的负载。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LoadSample {
    /// CPU 占用，单位百分比，100 表示占满一个核心，可以超过 100。
    pub cpu: f64,
    /// GPU 占用，单位百分比，100 表示占满整块 GPU；读不到时为 `None`。
    pub gpu: Option<f64>,
    /// 内存，单位字节。
    pub memory_bytes: u64,
}

impl LoadSample {
    /// 几个客户端相加。GPU 全都读不到时为 `None`。
    pub fn total<'a>(samples: impl IntoIterator<Item = &'a LoadSample>) -> LoadSample {
        let mut total = LoadSample::default();
        for sample in samples {
            total.cpu += sample.cpu;
            total.memory_bytes += sample.memory_bytes;
            if let Some(gpu) = sample.gpu {
                total.gpu = Some(total.gpu.unwrap_or(0.0) + gpu);
            }
        }
        total
    }
}

/// 从「GPU Engine」计数器的实例名里取出进程，只认画面用的引擎；其他引擎（复制、视频编解码等）为 `None`。
///
/// 实例名形如 `pid_1234_luid_0x00000000_0x0000D1C3_phys_0_eng_0_engtype_3D`。
/// 引擎的类型由显卡驱动命名：多数是 `3D`，也有 `High Priority 3D` 与 `Graphics_1` 这样的写法。
pub fn gpu_engine_pid(instance: &str) -> Option<Pid> {
    let (_, engine) = instance.split_once("engtype_")?;
    if !engine.contains("3D") && !engine.starts_with("Graphics") {
        return None;
    }
    let (pid, _) = instance.strip_prefix("pid_")?.split_once('_')?;
    pid.parse().ok()
}

/// 两次读数离得比这还近（秒）时差值不可靠，沿用旧基线。
const MIN_INTERVAL: f64 = 0.2;

/// 由累计值求占用。每次采样调用一次。
#[derive(Debug, Clone, Default)]
pub struct LoadMeter {
    /// PID → 上一次的读数与时刻。
    baselines: BTreeMap<Pid, (LoadCounters, f64)>,
}

impl LoadMeter {
    /// 记一次读数，返回与上次之间的占用。第一次出现的客户端只建基线，不在结果里。
    pub fn sample(&mut self, counters: &BTreeMap<Pid, LoadCounters>, now: f64) -> BTreeMap<Pid, LoadSample> {
        let mut result = BTreeMap::new();
        let mut next = BTreeMap::new();
        for (&pid, &current) in counters {
            let base = self.baselines.get(&pid).copied();
            if let Some((_, at)) = base
                && now - at < MIN_INTERVAL
            {
                next.extend(base.map(|base| (pid, base)));
                continue;
            }
            next.insert(pid, (current, now));
            let Some((before, at)) = base else { continue };
            let elapsed = now - at;
            // 累计值变小说明计数重新开始了（换了 GPU 引擎、客户端重建了设备），这一段按 0 计。
            let share = |now: f64, before: f64| (now - before).max(0.0) / elapsed * 100.0;
            let gpu = current
                .gpu_seconds
                .zip(before.gpu_seconds)
                .map(|(now, before)| share(now, before).min(100.0));
            let sample = LoadSample {
                cpu: share(current.cpu_seconds, before.cpu_seconds),
                gpu,
                memory_bytes: current.memory_bytes,
            };
            result.insert(pid, sample);
        }
        self.baselines = next;
        result
    }
}

/// 曲线上的一个点：全部客户端之和。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoadPoint {
    /// 时刻（单调时钟秒数）。
    pub at: f64,
    /// CPU 之和。
    pub cpu: f64,
    /// GPU 之和；读不到时为 `None`。
    pub gpu: Option<f64>,
    /// 当时限帧是否生效。
    pub limited: bool,
}

/// 历史保留多久，单位秒。
pub const HISTORY_SPAN: f64 = 120.0;

/// 最近两分钟的合计，供曲线使用。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadHistory {
    /// 按时间先后排列的点。
    points: Vec<LoadPoint>,
}

impl LoadHistory {
    /// 全部的点。
    pub fn points(&self) -> &[LoadPoint] {
        &self.points
    }

    /// 加一个点并删掉过期的。
    pub fn push(&mut self, point: LoadPoint) {
        self.points.push(point);
        self.points.retain(|p| point.at - p.at <= HISTORY_SPAN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 历史只保留两分钟。
    #[test]
    fn history_keeps_two_minutes() {
        let mut history = LoadHistory::default();
        for second in 0..=200 {
            history.push(LoadPoint {
                at: f64::from(second),
                cpu: 1.0,
                gpu: None,
                limited: false,
            });
        }
        assert_eq!(history.points().len(), 121);
        assert!((history.points()[0].at - 80.0).abs() < f64::EPSILON);
    }

    /// 合计：GPU 只加读得到的，全都读不到时为空。
    #[test]
    fn total_skips_missing_gpu() {
        let sample = |gpu| LoadSample {
            cpu: 10.0,
            gpu,
            memory_bytes: 5,
        };
        assert_eq!(LoadSample::total(&[sample(None), sample(None)]).gpu, None);
        let total = LoadSample::total(&[sample(Some(3.0)), sample(None)]);
        assert_eq!(total.gpu, Some(3.0));
        assert_eq!(total.memory_bytes, 10);
    }

    /// GPU 计数器的实例名：只认画面引擎，取出 PID。
    #[test]
    fn gpu_engine_names() {
        let name =
            |engine: &str| format!("pid_1234_luid_0x00000000_0x0000D1C3_phys_0_eng_0_engtype_{engine}");
        for engine in ["3D", "High Priority 3D", "Graphics_1"] {
            assert_eq!(gpu_engine_pid(&name(engine)), Some(1234), "{engine}");
        }
        for engine in ["Copy", "VideoDecode", "Compute_0", ""] {
            assert_eq!(gpu_engine_pid(&name(engine)), None, "{engine}");
        }
        assert_eq!(gpu_engine_pid("_Total"), None);
        assert_eq!(gpu_engine_pid("pid_x_engtype_3D"), None);
    }
}
