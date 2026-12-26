// SPDX-License-Identifier: GPL-3.0-or-later
//
// 客户端的负载样本与历史（docs/design-fps-limit.md 3.1 节），纯逻辑。
// 平台层读出累计值（用了多少秒 CPU、多少秒 GPU、出了多少帧），这里由两次累计值之差算出占用。

import Foundation

/// 平台层读出的一个进程的累计值。
public struct LoadCounters: Sendable, Equatable {
    /// 累计用掉的 CPU 时间，单位秒，多个核心的相加。
    public var cpuSeconds: Double
    /// 累计用掉的 GPU 时间，单位秒；系统不提供时为 nil。
    public var gpuSeconds: Double?
    /// 当前占用的内存，单位字节。
    public var memoryBytes: UInt64
    /// 进程已经运行了多少秒。
    public var age: Double?

    /// 用各累计值建一条记录。
    public init(cpuSeconds: Double, gpuSeconds: Double?, memoryBytes: UInt64, age: Double? = nil) {
        self.cpuSeconds = cpuSeconds
        self.gpuSeconds = gpuSeconds
        self.memoryBytes = memoryBytes
        self.age = age
    }
}

/// 一个客户端在一段时间内的负载。
public struct LoadSample: Sendable, Equatable {
    /// CPU 占用，单位百分比，100 表示占满一个核心，可以超过 100。
    public var cpu: Double
    /// GPU 占用，单位百分比，100 表示占满整块 GPU；读不到时为 nil。
    public var gpu: Double?
    /// 内存，单位字节。
    public var memoryBytes: UInt64
    /// 实际帧数；读不到（缩略图隐藏、没有录制权限）时为 nil。
    public var fps: Double?

    /// 用各项占用建一个样本。
    public init(cpu: Double, gpu: Double?, memoryBytes: UInt64, fps: Double?) {
        self.cpu = cpu
        self.gpu = gpu
        self.memoryBytes = memoryBytes
        self.fps = fps
    }

    /// 几个客户端相加。GPU 与帧数全都读不到时为 nil；帧数相加没有意义，合计里不给。
    public static func total(_ samples: some Collection<LoadSample>) -> LoadSample {
        let gpu = samples.compactMap(\.gpu)
        return LoadSample(cpu: samples.reduce(0) { $0 + $1.cpu }, gpu: gpu.isEmpty ? nil : gpu.reduce(0, +),
                          memoryBytes: samples.reduce(0) { $0 + $1.memoryBytes }, fps: nil)
    }
}

/// 由累计值求占用。每次采样调用一次。
public struct LoadMeter: Sendable {
    /// 上一次的读数。
    private struct Baseline {
        var counters: LoadCounters
        var frames: Int?
        var at: Double
    }

    /// PID → 上一次的读数。
    private var baselines: [Int32: Baseline] = [:]

    /// 建一个空的计量器。
    public init() {}

    /// 记一次读数，返回与上次之间的占用。第一次出现的客户端只建基线，不在结果里。
    ///
    /// - Parameters:
    ///   - frames: 捕获流累计数到的画面数；没有捕获流的客户端不在里面。
    public mutating func sample(counters: [Int32: LoadCounters], frames: [Int32: Int], now: Double) -> [Int32: LoadSample] {
        var result: [Int32: LoadSample] = [:]
        var next: [Int32: Baseline] = [:]
        for (pid, current) in counters {
            let base = baselines[pid]
            // 两次读数离得太近时差值不可靠，沿用旧基线，等下一次。
            if let base, now - base.at < 0.2 {
                next[pid] = base
                continue
            }
            next[pid] = Baseline(counters: current, frames: frames[pid], at: now)
            guard let base else { continue }
            let elapsed = now - base.at
            // 累计值变小说明计数重新开始了（GPU 连接重建、捕获流重建），这一段按 0 计或视为读不到。
            let cpu = max(0, current.cpuSeconds - base.counters.cpuSeconds) / elapsed * 100
            var gpu: Double?
            if let now = current.gpuSeconds, let before = base.counters.gpuSeconds {
                gpu = min(max(0, now - before) / elapsed * 100, 100)
            }
            var fps: Double?
            if let now = frames[pid], let before = base.frames, now >= before { fps = Double(now - before) / elapsed }
            result[pid] = LoadSample(cpu: cpu, gpu: gpu, memoryBytes: current.memoryBytes, fps: fps)
        }
        baselines = next
        return result
    }
}

/// 曲线上的一个点：全部客户端之和。
public struct LoadPoint: Sendable, Equatable, Identifiable {
    /// 时刻（单调时钟秒数）。
    public var at: Double
    /// CPU 之和。
    public var cpu: Double
    /// GPU 之和；读不到时为 nil。
    public var gpu: Double?
    /// 当时是否有客户端受限。
    public var isLimited: Bool

    public var id: Double { at }

    /// 用时刻、合计与是否受限建一个点。
    public init(at: Double, cpu: Double, gpu: Double?, isLimited: Bool) {
        self.at = at
        self.cpu = cpu
        self.gpu = gpu
        self.isLimited = isLimited
    }
}

/// 最近两分钟的合计，供曲线使用。
public struct LoadHistory: Sendable, Equatable {
    /// 保留多久，单位秒。
    public static let span = 120.0
    /// 按时间先后排列的点。
    public private(set) var points: [LoadPoint] = []

    /// 建一个空的历史。
    public init() {}

    /// 加一个点并删掉过期的。
    public mutating func append(_ point: LoadPoint) {
        points.append(point)
        points.removeAll { point.at - $0.at > Self.span }
    }
}
