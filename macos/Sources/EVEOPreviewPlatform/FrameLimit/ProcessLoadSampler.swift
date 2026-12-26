// SPDX-License-Identifier: GPL-3.0-or-later
//
// 进程负载的读取（docs/design-fps-limit.md 3.1 节、事实 F5），不需要额外权限。
// - CPU 与内存：`proc_pid_rusage`。时间以 mach 时间为单位，要换算。内存取 physical footprint，与活动监视器一致。
// - GPU：IOKit 注册表里显卡驱动的每个用户连接带着创建它的进程与累计的 GPU 时间（`AppUsage`）。
//   同一进程可以有几个连接，相加。老系统或 Intel 机型可能没有这一项，这时 GPU 为 nil，界面显示「—」。

import Darwin
import EVEOPreviewCore
import Foundation
import IOKit

/// 读进程的累计 CPU、GPU 时间与内存。
public actor ProcessLoadSampler: LoadSampling {
    /// 建一个读取器。
    public init() {}

    public func counters(for pids: [Int32]) async -> [Int32: LoadCounters] {
        let gpu = Self.gpuSeconds(for: Set(pids))
        var result: [Int32: LoadCounters] = [:]
        for pid in pids {
            guard let usage = Self.usage(of: pid) else { continue }
            result[pid] = LoadCounters(
                cpuSeconds: MachClock.seconds(ticks: usage.ri_user_time + usage.ri_system_time),
                gpuSeconds: gpu[pid], memoryBytes: usage.ri_phys_footprint, age: Self.age(usage))
        }
        return result
    }

    public nonisolated func age(of pid: Int32) -> Double? {
        Self.usage(of: pid).map(Self.age)
    }

    // MARK: - 私有

    /// 进程已经运行了多少秒。
    private static func age(_ usage: rusage_info_v4) -> Double {
        let now = MachClock.now
        return now > usage.ri_proc_start_abstime ? MachClock.seconds(ticks: now - usage.ri_proc_start_abstime) : 0
    }

    /// 进程的资源用量；进程不存在时返回 nil。
    private static func usage(of pid: Int32) -> rusage_info_v4? {
        var info = rusage_info_v4()
        let status = withUnsafeMutablePointer(to: &info) { pointer in
            // C 接口的参数类型是 rusage_info_t *，实际指向按版本号约定的结构。
            pointer.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
                proc_pid_rusage(pid, RUSAGE_INFO_V4, $0)
            }
        }
        return status == 0 ? info : nil
    }

    /// 各进程累计的 GPU 时间，单位秒。没有读到的进程不在结果里。
    private static func gpuSeconds(for pids: Set<Int32>) -> [Int32: Double] {
        var iterator: io_iterator_t = 0
        guard IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOAccelerator"), &iterator) == KERN_SUCCESS
        else { return [:] }
        defer { IOObjectRelease(iterator) }
        var result: [Int32: Double] = [:]
        // 有几块显卡就有几个服务，各自的用户连接都要看。
        while case let service = IOIteratorNext(iterator), service != 0 {
            defer { IOObjectRelease(service) }
            var children: io_iterator_t = 0
            guard IORegistryEntryGetChildIterator(service, kIOServicePlane, &children) == KERN_SUCCESS else { continue }
            defer { IOObjectRelease(children) }
            while case let client = IOIteratorNext(children), client != 0 {
                defer { IOObjectRelease(client) }
                guard let pid = creator(of: client), pids.contains(pid), let seconds = accumulatedTime(of: client) else { continue }
                result[pid, default: 0] += seconds
            }
        }
        return result
    }

    /// 用户连接是哪个进程建的。属性的格式是「pid 49669, exefile」。
    private static func creator(of client: io_registry_entry_t) -> Int32? {
        guard let text = property("IOUserClientCreator", of: client) as? String, text.hasPrefix("pid ") else { return nil }
        return Int32(text.dropFirst(4).prefix { $0.isNumber })
    }

    /// 用户连接累计的 GPU 时间，单位秒；没有这一项时返回 nil。
    private static func accumulatedTime(of client: io_registry_entry_t) -> Double? {
        guard let usages = property("AppUsage", of: client) as? [[String: Any]] else { return nil }
        // 每个图形接口（Metal、GL）一项，单位纳秒。
        let nanoseconds = usages.compactMap { ($0["accumulatedGPUTime"] as? NSNumber)?.doubleValue }
        return nanoseconds.isEmpty ? nil : nanoseconds.reduce(0, +) / 1_000_000_000
    }

    /// 读注册表里的一个属性。
    private static func property(_ name: String, of entry: io_registry_entry_t) -> Any? {
        IORegistryEntryCreateCFProperty(entry, name as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue()
    }
}
