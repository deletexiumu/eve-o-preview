// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「帧率与负载」页的监视器（docs/design-fps-limit.md 第 3、5 节），对应 macOS 的 FrameLimitController+Monitor.swift：
// - 只在页面可见时采样，每秒一次。读性能计数器要几到几十毫秒，放在后台线程；线程在页面可见时才存在。
// - 采样函数由可执行文件交进来（平台层的 load 模块），这里不依赖 windows crate，用假的采样函数在 Linux 上测试。
// - 对比期间由 limit_override 告诉应用此刻应该限还是不限，应用据此改驱动；结束后回到配置的值。

//! 客户端负载的监视与限制前后对比的调度。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

use eveo_core::load::{
    AbortReason, LoadComparison, LoadCounters, LoadHistory, LoadMeter, LoadPoint, LoadSample, Outcome, Phase,
    Progress, Tick,
};
use eveo_core::model::Pid;

use crate::log::Logger;

/// 采样的间隔，单位秒。
const SAMPLE_INTERVAL: f64 = 1.0;

/// 监视器的日志。
const LOG: Logger = Logger::new("Load");

/// 读一批进程的累计值。读不到的进程不在结果里。
pub type SampleFn = Box<dyn FnMut(&[Pid]) -> BTreeMap<Pid, LoadCounters>>;

/// 在后台线程里建采样函数：它持有的系统句柄只在那个线程上用。
pub type SamplerFactory = Arc<dyn Fn() -> SampleFn + Send + Sync>;

/// 每次推进时应用交来的现状。
#[derive(Debug, Clone, Default)]
pub struct LoadContext {
    /// 在线客户端的 PID。
    pub clients: BTreeSet<Pid>,
    /// 正在使用的客户端。
    pub active: Option<Pid>,
    /// 限帧此刻是否生效（曲线上标出）。
    pub limited: bool,
    /// 对比当前阶段要求的状态是否已经生效；不在对比时不用。
    pub applied: bool,
}

/// 后台采样线程。丢掉它时请求通道关闭，线程随之结束。
struct Worker {
    /// 发请求：要读哪些进程。
    requests: Sender<Vec<Pid>>,
    /// 收结果。
    results: Receiver<BTreeMap<Pid, LoadCounters>>,
    /// 有请求还没收到结果。
    waiting: bool,
}

/// 监视器，由应用持有，在主线程上调用。
pub struct LoadMonitor {
    /// 建采样函数。
    factory: SamplerFactory,
    /// 采样线程；页面不可见时为 `None`。
    worker: Option<Worker>,
    /// 下次采样的时刻（单调时钟秒数）。
    due: f64,
    /// 由累计值求占用。
    meter: LoadMeter,
    /// 最近一秒每个客户端的占用。
    samples: BTreeMap<Pid, LoadSample>,
    /// 最近两分钟的合计。
    history: LoadHistory,
    /// 正在进行的对比。
    comparison: Option<LoadComparison>,
    /// 最近一次对比的结果。
    outcome: Option<Outcome>,
    /// 最近一次对比中止的原因。
    abort: Option<AbortReason>,
}

impl LoadMonitor {
    /// 建一个监视器，不起线程。
    pub fn new(factory: SamplerFactory) -> Self {
        Self {
            factory,
            worker: None,
            due: 0.0,
            meter: LoadMeter::default(),
            samples: BTreeMap::new(),
            history: LoadHistory::default(),
            comparison: None,
            outcome: None,
            abort: None,
        }
    }

    /// 最近一秒每个客户端的占用。
    pub fn samples(&self) -> &BTreeMap<Pid, LoadSample> {
        &self.samples
    }

    /// 最近两分钟的合计。
    pub fn history(&self) -> &LoadHistory {
        &self.history
    }

    /// 对比的阶段与完成的比例；不在对比时为 `None`。
    pub fn progress(&self, now: f64) -> Option<(Phase, f64)> {
        self.comparison.as_ref().map(|c| (c.phase(), c.fraction(now)))
    }

    /// 最近一次对比的结果。
    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    /// 最近一次对比中止的原因。
    pub fn abort_reason(&self) -> Option<AbortReason> {
        self.abort
    }

    /// 对比要求的状态：`Some(false)` 不限，`Some(true)` 限，`None` 听配置的。
    pub fn limit_override(&self) -> Option<bool> {
        self.comparison.as_ref().map(LoadComparison::limit_override)
    }

    /// 页面变为可见或不可见。离开页面时进行中的对比作废。
    pub fn set_visible(&mut self, visible: bool, now: f64) {
        if visible == self.worker.is_some() {
            return;
        }
        if !visible {
            self.worker = None;
            self.cancel();
            return;
        }
        // 上次看这一页时的数据已经过时，从头开始；上次对比的结果留着。
        self.meter = LoadMeter::default();
        self.history = LoadHistory::default();
        self.samples.clear();
        self.due = now;
        self.worker = self.spawn();
    }

    /// 起采样线程；起不来（系统资源耗尽）时只记日志，下次推进再试。
    fn spawn(&self) -> Option<Worker> {
        let (requests, inbox) = mpsc::channel::<Vec<Pid>>();
        let (outbox, results) = mpsc::channel();
        let factory = Arc::clone(&self.factory);
        let spawned = thread::Builder::new().name("eveo-load".into()).spawn(move || {
            let mut sample = factory();
            // 请求通道关闭（页面不可见）或结果没人收时结束。
            while let Ok(pids) = inbox.recv() {
                if outbox.send(sample(&pids)).is_err() {
                    break;
                }
            }
        });
        match spawned {
            Ok(_) => Some(Worker {
                requests,
                results,
                waiting: false,
            }),
            Err(error) => {
                LOG.error(format_args!("建不了负载采样的后台线程：{error}"));
                None
            }
        }
    }

    /// 开始对比。页面不可见、没有客户端或已经在对比时什么都不做。
    pub fn start(&mut self, context: &LoadContext, now: f64) {
        if self.worker.is_none() || self.comparison.is_some() || context.clients.is_empty() {
            return;
        }
        self.outcome = None;
        self.abort = None;
        self.comparison = Some(LoadComparison::new(now, context.clients.clone(), context.active));
    }

    /// 用户取消对比，或离开了页面。
    pub fn cancel(&mut self) {
        self.stop(AbortReason::Cancelled);
    }

    /// 以给出的原因中止对比；不在对比时什么都不做。
    pub fn stop(&mut self, reason: AbortReason) {
        if self.comparison.take().is_some() {
            self.abort = Some(reason);
        }
    }

    /// 在主循环的定时器里调用：到点就发一次采样请求，收到结果就算出占用并推进对比。
    /// 有新样本时返回 true（调用方刷新页面，并按 limit_override 核对限帧）。
    pub fn tick(&mut self, context: &LoadContext, now: f64) -> bool {
        let Some(worker) = &mut self.worker else {
            return false;
        };
        // 上一次还没读完就不再发：读得慢时宁可少几个点，也不排队。
        if now >= self.due && !worker.waiting {
            self.due = now + SAMPLE_INTERVAL;
            worker.waiting = worker
                .requests
                .send(context.clients.iter().copied().collect())
                .is_ok();
        }
        let counters = match worker.results.try_recv() {
            Ok(counters) => counters,
            Err(TryRecvError::Empty) => return false,
            // 线程异常结束：重新起一个。
            Err(TryRecvError::Disconnected) => {
                self.worker = self.spawn();
                return false;
            }
        };
        worker.waiting = false;
        self.record(&counters, context, now);
        true
    }

    /// 记一次读数：算出占用、加一个点、推进对比。
    fn record(&mut self, counters: &BTreeMap<Pid, LoadCounters>, context: &LoadContext, now: f64) {
        self.samples = self.meter.sample(counters, now);
        if !self.samples.is_empty() {
            let total = LoadSample::total(self.samples.values());
            self.history.push(LoadPoint {
                at: now,
                cpu: total.cpu,
                gpu: total.gpu,
                limited: context.limited,
            });
        }
        let Some(comparison) = &mut self.comparison else {
            return;
        };
        let progress = comparison.advance(&Tick {
            now,
            clients: &context.clients,
            active: context.active,
            applied: context.applied,
            // 驱动限帧没有校准过程，生效后就是稳定的。
            converged: true,
            samples: &self.samples,
        });
        match progress {
            Progress::Running => {}
            Progress::Finished(outcome) => {
                self.comparison = None;
                self.outcome = Some(outcome);
            }
            Progress::Aborted(reason) => self.stop(reason),
        }
    }
}

#[cfg(test)]
#[path = "load_monitor_tests.rs"]
mod tests;
