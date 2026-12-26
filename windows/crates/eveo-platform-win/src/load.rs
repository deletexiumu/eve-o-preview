// SPDX-License-Identifier: GPL-3.0-or-later
//
// 读客户端进程的负载（docs/design-fps-limit.md 第 5 节），对应 macOS 的 ProcessLoadSampler：
// - CPU 与内存：GetProcessTimes、K32GetProcessMemoryInfo，只要 PROCESS_QUERY_LIMITED_INFORMATION，
//   这个权限对管理员权限的进程也能拿到；
// - GPU：任务管理器用的「GPU Engine」性能计数器。占用百分比的原始值是引擎为这个进程忙碌的累计时间（100 纳秒），
//   直接取原始值，由 Core 按两次之差算占用，与 CPU 的算法一致，也不受两次采集间隔的影响。
// 全部是系统提供的统计，不注入、不读游戏的内存。只在负载监视器的后台线程上用。

//! 进程的 CPU、GPU 与内存累计值。

use std::collections::{BTreeMap, BTreeSet};

use eveo_core::load::{LoadCounters, gpu_engine_pid};
use eveo_core::model::Pid;
use windows::Win32::Foundation::{ERROR_SUCCESS, FILETIME};
use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    PDH_RAW_COUNTER_ITEM_W, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetRawCounterArrayW, PdhOpenQueryW,
};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::core::{PCWSTR, w};

use crate::process::OwnedHandle;

/// FILETIME 与 GPU 计数器的单位：100 纳秒。
const TICKS_PER_SECOND: f64 = 1e7;

/// 负载采样器。持有性能计数器的查询，要在同一个线程上建立与使用。
#[derive(Default)]
pub struct LoadSampler {
    /// GPU 计数器的查询；还没建或建不了时为 `None`。
    gpu: Option<GpuQuery>,
    /// 上次读不到 GPU 的进程。同一批进程只为它们重建一次查询，免得每秒重建。
    missing: BTreeSet<Pid>,
}

impl LoadSampler {
    /// 建一个采样器；第一次采样时才打开计数器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 读一批进程的累计值。已经退出或打不开的进程不在结果里。
    pub fn sample(&mut self, pids: &[Pid]) -> BTreeMap<Pid, LoadCounters> {
        if pids.is_empty() {
            return BTreeMap::new();
        }
        // GPU 的计数器一次给出全部进程，先读一遍再按进程取。
        let gpu = self.gpu_seconds(pids);
        pids.iter()
            .filter_map(|&pid| {
                let (cpu_seconds, memory_bytes) = cpu_and_memory(pid)?;
                let counters = LoadCounters {
                    cpu_seconds,
                    gpu_seconds: gpu.get(&pid).copied(),
                    memory_bytes,
                };
                Some((pid, counters))
            })
            .collect()
    }

    /// 每个进程累计用掉的 GPU 秒数。读不到的进程不在结果里。
    fn gpu_seconds(&mut self, pids: &[Pid]) -> BTreeMap<Pid, f64> {
        let mut seconds = self.collect_gpu();
        let missing: BTreeSet<Pid> = pids
            .iter()
            .copied()
            .filter(|pid| !seconds.contains_key(pid))
            .collect();
        // 刚启动的客户端可能不在查询已知的实例里：重建一次查询再读。
        if !missing.is_empty() && missing != self.missing {
            self.gpu = None;
            seconds = self.collect_gpu();
        }
        self.missing = pids
            .iter()
            .copied()
            .filter(|pid| !seconds.contains_key(pid))
            .collect();
        seconds
    }

    /// 采集一次 GPU 计数器，必要时先建查询；失败时丢掉查询，下次重建。
    fn collect_gpu(&mut self) -> BTreeMap<Pid, f64> {
        if self.gpu.is_none() {
            self.gpu = GpuQuery::open();
        }
        let seconds = self.gpu.as_ref().and_then(GpuQuery::collect);
        if seconds.is_none() {
            self.gpu = None;
        }
        seconds.unwrap_or_default()
    }
}

/// 一个进程累计用掉的 CPU 秒数与当前的工作集。
fn cpu_and_memory(pid: Pid) -> Option<(f64, u64)> {
    // SAFETY: 只请求查询权限，失败时返回错误；句柄由 OwnedHandle 关闭。
    let handle = OwnedHandle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: 四个输出位置都有效。
    unsafe { GetProcessTimes(handle.0, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut memory = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    // SAFETY: memory 是有效的输出位置，大小如实给出。
    unsafe { K32GetProcessMemoryInfo(handle.0, &mut memory, size) }
        .ok()
        .ok()?;
    let ticks = ticks(kernel) + ticks(user);
    Some((ticks as f64 / TICKS_PER_SECOND, memory.WorkingSetSize as u64))
}

/// FILETIME 的 100 纳秒计数。
fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// 「GPU Engine」计数器的查询。
struct GpuQuery {
    /// 查询，Drop 时关闭（计数器随它释放）。
    query: PDH_HQUERY,
    /// 全部实例的占用计数器。
    counter: PDH_HCOUNTER,
}

impl Drop for GpuQuery {
    fn drop(&mut self) {
        // SAFETY: 查询由 PdhOpenQueryW 得到，只在这里关闭一次。
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

impl GpuQuery {
    /// 打开查询。系统没有这组计数器（没有 WDDM 2.0 的显卡驱动、计数器被停用）时为 `None`。
    fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: 不指定数据源（实时数据），query 是有效的输出位置。
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != ERROR_SUCCESS.0 {
            return None;
        }
        // 先交给守卫，下面失败时也会关闭。
        let mut opened = Self {
            query,
            counter: PDH_HCOUNTER::default(),
        };
        let path = w!("\\GPU Engine(*)\\Utilization Percentage");
        // SAFETY: 查询有效；用英文名添加，在任何语言的系统上都认得。
        let status = unsafe { PdhAddEnglishCounterW(opened.query, path, 0, &mut opened.counter) };
        (status == ERROR_SUCCESS.0).then_some(opened)
    }

    /// 采集一次，按进程把 3D 引擎的累计忙碌时间相加（单位秒）。
    fn collect(&self) -> Option<BTreeMap<Pid, f64>> {
        // SAFETY: 查询有效。
        if unsafe { PdhCollectQueryData(self.query) } != ERROR_SUCCESS.0 {
            return None;
        }
        let (mut bytes, mut count) = (0u32, 0u32);
        // SAFETY: 不给缓冲区时只返回需要的字节数。
        let status = unsafe { PdhGetRawCounterArrayW(self.counter, &mut bytes, &mut count, None) };
        // 此刻没有任何进程在用 GPU：查询本身没有问题，不必重建。
        if status == ERROR_SUCCESS.0 && count == 0 {
            return Some(BTreeMap::new());
        }
        if status != PDH_MORE_DATA {
            return None;
        }
        // 名字的字符串也放在这块缓冲区里（条目之后），所以按字节数而不是条目数分配；
        // 用条目类型的向量保证对齐。
        let capacity = (bytes as usize).div_ceil(size_of::<PDH_RAW_COUNTER_ITEM_W>());
        let mut buffer = vec![PDH_RAW_COUNTER_ITEM_W::default(); capacity];
        // SAFETY: 缓冲区不小于 bytes 字节，对齐正确。
        let status = unsafe {
            PdhGetRawCounterArrayW(self.counter, &mut bytes, &mut count, Some(buffer.as_mut_ptr()))
        };
        if status != ERROR_SUCCESS.0 {
            return None;
        }
        // 一个进程在每个 GPU 引擎上各有一条，双显卡的机器上每块显卡也各有一组，全部相加。
        let mut seconds = BTreeMap::new();
        for item in buffer.iter().take(count as usize) {
            // 实例刚消失时这一条无效，跳过。
            if !matches!(
                item.RawValue.CStatus,
                PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
            ) {
                continue;
            }
            // SAFETY: 成功返回时 szName 指向缓冲区里以 NUL 结尾的字符串。
            let Ok(name) = (unsafe { item.szName.to_string() }) else {
                continue;
            };
            if let Some(pid) = gpu_engine_pid(&name) {
                *seconds.entry(pid).or_insert(0.0) += item.RawValue.FirstValue as f64 / TICKS_PER_SECOND;
            }
        }
        Some(seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 本进程：忙一会儿后累计的 CPU 时间变多，内存不为零；不存在的进程不在结果里。
    #[test]
    fn samples_own_process() {
        let own = std::process::id();
        let mut sampler = LoadSampler::new();
        let first = sampler.sample(&[own, u32::MAX]);
        assert_eq!(first.len(), 1);
        let started = std::time::Instant::now();
        while started.elapsed().as_millis() < 200 {
            std::hint::black_box(started.elapsed());
        }
        let second = sampler.sample(&[own]);
        assert!(second[&own].cpu_seconds > first[&own].cpu_seconds);
        assert!(second[&own].memory_bytes > 0);
    }
}
