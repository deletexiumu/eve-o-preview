// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一致性测试：客户端负载与限制前后对比，用例在 shared/fixtures/load，与 Windows 版共用
// （docs/windows/architecture.md 5.4 节）。Windows 端的对应测试是 windows/crates/eveo-core/tests/shared_load.rs。

import Foundation
import Testing
import EVEOPreviewCore

/// 与 Windows 版共用的负载用例。
struct SharedLoadFixtureTests {
    /// cases.json 的顶层。
    private struct File: Decodable {
        let comparison: [ComparisonCase]
        let meter: [MeterCase]
        let change: [ChangeCase]
    }

    /// 一个样本。
    private struct Sample: Decodable {
        let cpu: Double
        let gpu: Double?
        let memory: Double

        /// Core 的样本；用例里没有帧数。
        var value: LoadSample { LoadSample(cpu: cpu, gpu: gpu, memoryBytes: UInt64(memory), fps: nil) }
    }

    /// 前后两个平均值。
    private struct Pair: Decodable {
        let before: Sample
        let after: Sample
    }

    /// 一次对比。
    private struct ComparisonCase: Decodable {
        /// 到 `until` 为止每秒的输入。
        struct Segment: Decodable {
            let until: Int
            let clients: [Int32]
            let active: Int32?
            let applied: Bool
            let converged: Bool
            let samples: [String: Sample]
        }

        /// 结局。
        struct End: Decodable {
            let at: Int
            let result: String
            let clients: [String: Pair]?
            let total: Pair?
        }

        /// 某一秒之后的阶段。
        struct PhaseMark: Decodable {
            let at: Int
            let phase: String

            init(from decoder: any Decoder) throws {
                var list = try decoder.unkeyedContainer()
                at = try list.decode(Int.self)
                phase = try list.decode(String.self)
            }
        }

        let name: String
        let clients: [Int32]
        let active: Int32?
        let segments: [Segment]
        let phases: [PhaseMark]
        let end: End
    }

    /// 由累计值求占用。
    private struct MeterCase: Decodable {
        struct Counters: Decodable {
            let cpuSeconds: Double
            let gpuSeconds: Double?
            let memory: Double
        }

        struct Step: Decodable {
            let at: Double
            let counters: [String: Counters]
            let expected: [String: Sample]
        }

        let name: String
        let steps: [Step]
    }

    /// 变化率。
    private struct ChangeCase: Decodable {
        let before: Double?
        let after: Double?
        let expected: Double?
    }

    /// 读用例文件。
    private static func load() throws -> File {
        let url = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("shared/fixtures/load/cases.json")
        return try JSONDecoder().decode(File.self, from: Data(contentsOf: url))
    }

    /// 允许浮点误差地比较两个可选数。
    private static func isClose(_ lhs: Double?, _ rhs: Double?) -> Bool {
        guard let lhs, let rhs else { return lhs == nil && rhs == nil }
        return abs(lhs - rhs) < 0.000001
    }

    /// 比较样本。
    private static func expect(_ actual: LoadSample?, _ expected: Sample, _ name: String) {
        guard let actual else {
            Issue.record("\(name)：缺少样本")
            return
        }
        #expect(isClose(actual.cpu, expected.cpu), "\(name)：cpu \(actual.cpu)")
        #expect(isClose(actual.gpu, expected.gpu), "\(name)：gpu \(String(describing: actual.gpu))")
        #expect(actual.memoryBytes == UInt64(expected.memory), "\(name)：memory")
    }

    @Test("对比的阶段、中止与平均值")
    func comparison() throws {
        for item in try Self.load().comparison {
            var comparison = LoadComparison(now: 0, clients: Set(item.clients), active: item.active)
            var phase = ""
            var progress = LoadComparison.Progress.running
            var second = 0
            while progress == .running, second < 100 {
                second += 1
                guard let segment = item.segments.first(where: { second <= $0.until }) else { break }
                let samples = Dictionary(uniqueKeysWithValues: segment.samples.map { (Int32($0.key)!, $0.value.value) })
                progress = comparison.advance(LoadComparison.Tick(
                    now: Double(second), clients: Set(segment.clients), active: segment.active,
                    isApplied: segment.applied, isConverged: segment.converged, samples: samples))
                if let mark = item.phases.first(where: { $0.at == second }) { phase = mark.phase }
                if progress == .running {
                    #expect(comparison.phase.rawValue == phase, "\(item.name)：第 \(second) 秒")
                    #expect(comparison.limitOverride == (phase == "settleAfter" || phase == "after"), "\(item.name)")
                    #expect((0...1).contains(comparison.fraction(now: Double(second))), "\(item.name)")
                }
            }
            #expect(second == item.end.at, "\(item.name)：结束的时刻 \(second)")
            switch progress {
            case .running:
                Issue.record("\(item.name)：没有结束")
            case .aborted(let reason):
                #expect(reason.rawValue == item.end.result, "\(item.name)")
            case .finished(let outcome):
                #expect(item.end.result == "finished", "\(item.name)")
                let expected = item.end.clients ?? [:]
                #expect(outcome.clients.count == expected.count, "\(item.name)")
                for (pid, pair) in expected {
                    let actual = outcome.clients[Int32(pid)!]
                    Self.expect(actual?.before, pair.before, "\(item.name) \(pid) 前")
                    Self.expect(actual?.after, pair.after, "\(item.name) \(pid) 后")
                }
                if let total = item.end.total {
                    Self.expect(outcome.total.before, total.before, "\(item.name) 合计 前")
                    Self.expect(outcome.total.after, total.after, "\(item.name) 合计 后")
                }
            }
        }
    }

    @Test("由累计值求占用")
    func meter() throws {
        for item in try Self.load().meter {
            var meter = LoadMeter()
            for step in item.steps {
                let counters = Dictionary(uniqueKeysWithValues: step.counters.map { pid, value in
                    (Int32(pid)!, LoadCounters(cpuSeconds: value.cpuSeconds, gpuSeconds: value.gpuSeconds,
                                               memoryBytes: UInt64(value.memory)))
                })
                let actual = meter.sample(counters: counters, frames: [:], now: step.at)
                #expect(actual.count == step.expected.count, "\(item.name)：时刻 \(step.at)")
                for (pid, expected) in step.expected {
                    Self.expect(actual[Int32(pid)!], expected, "\(item.name)：时刻 \(step.at)")
                }
            }
        }
    }

    @Test("变化率")
    func change() throws {
        for item in try Self.load().change {
            #expect(Self.isClose(LoadComparison.change(from: item.before, to: item.after), item.expected))
        }
    }
}
