// SPDX-License-Identifier: GPL-3.0-or-later
//
// 负载监视器的用例：假的采样函数按「读了几次」累加固定的占用，时钟由用例推进。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::*;

/// 假的采样：每读一次，每个进程多用 0.5 秒 CPU、0.25 秒 GPU。
fn factory(created: &Arc<AtomicUsize>) -> SamplerFactory {
    let created = Arc::clone(created);
    Arc::new(move || {
        created.fetch_add(1, Ordering::SeqCst);
        let mut reads = 0.0;
        Box::new(move |pids: &[Pid]| {
            reads += 1.0;
            let counters = LoadCounters {
                cpu_seconds: reads * 0.5,
                gpu_seconds: Some(reads * 0.25),
                memory_bytes: 1000,
            };
            pids.iter().map(|&pid| (pid, counters)).collect()
        })
    })
}

/// 两个客户端，正在用 101，限帧已生效。
fn context() -> LoadContext {
    LoadContext {
        clients: [101, 102].into(),
        active: Some(101),
        limited: true,
        applied: true,
    }
}

/// 相差一成以内。样本的时刻由后台线程取真实时间，与用例的时钟差几毫秒。
fn near(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() < expected * 0.1
}

/// 在时刻 `now` 推进，直到后台线程交回这一次的样本。
fn sample(monitor: &mut LoadMonitor, context: &LoadContext, now: f64) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !monitor.tick(context, now) {
        assert!(Instant::now() < deadline, "后台线程没有交回样本");
        thread::sleep(Duration::from_millis(1));
    }
}

/// 页面不可见时不起线程、不采样；可见后每秒一个点。
#[test]
fn samples_only_while_visible() {
    // 数一数建了几次采样函数：不可见时应当一次都没有。
    let created = Arc::new(AtomicUsize::new(0));
    let mut monitor = LoadMonitor::new(factory(&created));
    assert!(!monitor.tick(&context(), 0.0));
    assert_eq!(created.load(Ordering::SeqCst), 0);

    monitor.set_visible(true, 0.0);
    sample(&mut monitor, &context(), 0.0);
    // 第一次只建基线。
    assert!(monitor.samples().is_empty());
    // 没到一秒不再读。
    assert!(!monitor.tick(&context(), 0.5));
    sample(&mut monitor, &context(), 1.0);
    let one = monitor.samples()[&101];
    assert!(near(one.cpu, 50.0) && near(one.gpu.expect("GPU"), 25.0));
    let point = monitor.history().points()[0];
    assert!(near(point.cpu, 100.0));
    assert!(point.limited);

    // 离开再回来：中间没有采样，旧的点已经过时，历史从头开始。
    monitor.set_visible(false, 2.0);
    assert!(!monitor.tick(&context(), 2.0));
    monitor.set_visible(true, 3.0);
    assert!(monitor.history().points().is_empty());
}

/// 对比走完：前半段要求不限，后半段要求限，结束后听配置的，并给出结果。
#[test]
fn comparison_runs_to_the_end() {
    let mut monitor = LoadMonitor::new(factory(&Arc::default()));
    // 页面不可见时不能开始。
    monitor.start(&context(), 0.0);
    assert_eq!(monitor.limit_override(), None);
    monitor.set_visible(true, 0.0);
    sample(&mut monitor, &context(), 0.0);
    monitor.start(&context(), 0.0);
    assert_eq!(monitor.limit_override(), Some(false));
    // 记下对比先后要求的状态，每秒推进一次，最多一分钟。
    let mut seen = Vec::new();
    for second in 1..60 {
        sample(&mut monitor, &context(), f64::from(second));
        let Some(limited) = monitor.limit_override() else {
            break;
        };
        if seen.last() != Some(&limited) {
            seen.push(limited);
        }
    }
    // 先不限，再限，各一次。
    assert_eq!(seen, [false, true]);
    assert_eq!(monitor.abort_reason(), None);
    let outcome = monitor.outcome().expect("结果");
    assert_eq!(outcome.clients.len(), 2);
    assert!(near(outcome.total.before.cpu, 100.0));
}

/// 离开页面、客户端增减都会中止对比，中止后不再覆盖配置。
#[test]
fn comparison_aborts() {
    let mut monitor = LoadMonitor::new(factory(&Arc::default()));
    monitor.set_visible(true, 0.0);
    sample(&mut monitor, &context(), 0.0);
    monitor.start(&context(), 0.0);
    monitor.set_visible(false, 1.0);
    assert_eq!(monitor.limit_override(), None);
    assert_eq!(monitor.abort_reason(), Some(AbortReason::Cancelled));

    monitor.set_visible(true, 2.0);
    monitor.start(&context(), 2.0);
    // 重新开始时清掉上次的原因。
    assert_eq!(monitor.abort_reason(), None);
    // 有客户端退出：前后测的不是同一批，作废。
    let mut fewer = context();
    fewer.clients.remove(&102);
    sample(&mut monitor, &fewer, 2.0);
    assert_eq!(monitor.abort_reason(), Some(AbortReason::ClientsChanged));
    assert!(monitor.outcome().is_none());
}

/// 读数一直不回来：对比中止（驱动才会改回配置的值），并换一个线程接着采样。
#[test]
fn stuck_sampler_is_replaced() {
    let created = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&created);
    // 第一个线程的第二次读数卡住，之后的线程正常。
    let (release, gate) = mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(Some(gate));
    let factory: SamplerFactory = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        let mut gate = gate.lock().expect("锁").take();
        let mut reads = 0;
        Box::new(move |pids: &[Pid]| {
            reads += 1;
            if reads == 2
                && let Some(gate) = gate.take()
            {
                let _ = gate.recv();
            }
            pids.iter().map(|&pid| (pid, LoadCounters::default())).collect()
        })
    });
    let mut monitor = LoadMonitor::new(factory);
    monitor.set_visible(true, 0.0);
    sample(&mut monitor, &context(), 0.0);
    monitor.start(&context(), 0.0);
    // 对比在等「不限」生效后的样本。第二次读数发出后没有回来：没到期限时照常等。
    assert!(!monitor.tick(&context(), 1.0));
    assert!(!monitor.tick(&context(), 10.0));
    assert_eq!(monitor.limit_override(), Some(false));
    assert!(monitor.tick(&context(), 11.5));
    assert_eq!(monitor.limit_override(), None);
    assert_eq!(monitor.abort_reason(), Some(AbortReason::NotApplied));
    sample(&mut monitor, &context(), 13.0);
    assert_eq!(created.load(Ordering::SeqCst), 2);
    // 放开第一个线程，让它发现通道已关闭后结束。
    drop(release);
}
