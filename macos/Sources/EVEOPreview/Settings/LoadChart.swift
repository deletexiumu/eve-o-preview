// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「帧率与负载」页的一条曲线：最近两分钟全部客户端的 CPU 或 GPU 之和（docs/design-fps-limit.md 第 6 节）。
// CPU 与 GPU 的单位不同，各画一张图，不共用纵轴。限帧生效的时段用浅灰底色标出。
// 鼠标移到图上时显示那一刻的数值。

import Charts
import SwiftUI
import EVEOPreviewCore

/// 一条负载曲线。
struct LoadChart: View {
    /// 标题。
    let title: String
    /// 最近两分钟的点。
    let points: [LoadPoint]
    /// 取哪一项。
    let value: KeyPath<LoadPoint, Double?>

    /// 鼠标所在的横坐标（相对现在的秒数，不大于 0）；不在图上时为 nil。
    @State private var hovered: Double?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            // 标题行右侧是当前值；悬停时换成那一刻的值。
            HStack(alignment: .firstTextBaseline) {
                Text(title).font(.caption).foregroundStyle(.secondary)
                Spacer()
                Text(LoadFormat.percent((selected ?? points.last)?[keyPath: value])).font(.title3.weight(.semibold))
                    .monospacedDigit()
            }
            chart.frame(height: 110)
        }
        .frame(maxWidth: .infinity)
    }

    /// 图本身。横轴是相对最后一个点的秒数，右端固定是「现在」。
    private var chart: some View {
        Chart {
            ForEach(limitedSpans, id: \.lowerBound) { span in
                RectangleMark(xStart: .value("start", span.lowerBound), xEnd: .value("end", span.upperBound))
                    .foregroundStyle(Color.secondary.opacity(0.14))
            }
            ForEach(points) { point in
                if let y = point[keyPath: value] {
                    LineMark(x: .value("time", point.at - latest), y: .value("load", y))
                        .lineStyle(StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round))
                        .foregroundStyle(Color.accentColor)
                }
            }
            if let selected, let y = selected[keyPath: value] {
                RuleMark(x: .value("time", selected.at - latest))
                    .foregroundStyle(Color.secondary.opacity(0.5))
                PointMark(x: .value("time", selected.at - latest), y: .value("load", y))
                    .foregroundStyle(Color.accentColor)
            }
        }
        .chartXScale(domain: -LoadHistory.span...0)
        .chartYScale(domain: 0...ceiling)
        .chartXAxis {
            AxisMarks(values: [-120.0, -60, 0]) { mark in
                AxisValueLabel(anchor: mark.index == 0 ? .topLeading : mark.index == 2 ? .topTrailing : .top) {
                    if let seconds = mark.as(Double.self) {
                        Text(seconds == 0 ? L10n.load.chartNow : "−\(Int(-seconds)) s")
                    }
                }
            }
        }
        .chartYAxis {
            AxisMarks(values: [0, ceiling / 2, ceiling]) { mark in
                AxisGridLine().foregroundStyle(Color.secondary.opacity(0.2))
                AxisValueLabel {
                    if let percent = mark.as(Double.self) { Text("\(Int(percent))%") }
                }
            }
        }
        .chartOverlay { proxy in
            // 系统的 chartXSelection 在 macOS 上要按住拖动才响应，这里直接接鼠标悬停。
            GeometryReader { geometry in
                Rectangle().fill(.clear).contentShape(Rectangle())
                    .onContinuousHover { phase in
                        guard case .active(let location) = phase, let frame = proxy.plotFrame else {
                            hovered = nil
                            return
                        }
                        hovered = proxy.value(atX: location.x - geometry[frame].minX, as: Double.self)
                    }
            }
        }
        .accessibilityLabel(title)
    }

    /// 最后一个点的时刻。
    private var latest: Double { points.last?.at ?? 0 }

    /// 离鼠标最近的点。
    private var selected: LoadPoint? {
        guard let hovered else { return nil }
        return points.min { abs($0.at - latest - hovered) < abs($1.at - latest - hovered) }
    }

    /// 纵轴的上限：取整到好读的刻度，至少 20%，免得很低的占用被画成大起大落。
    private var ceiling: Double {
        let highest = points.compactMap { $0[keyPath: value] }.max() ?? 0
        let steps: [Double] = [20, 40, 60, 100, 200, 300, 400, 600, 800, 1000, 1600, 2400]
        return steps.first { $0 >= highest * 1.05 } ?? (highest / 1000).rounded(.up) * 1000
    }

    /// 限帧生效的时段，单位是相对现在的秒数。每个点代表它之前的那一秒。
    private var limitedSpans: [ClosedRange<Double>] {
        var spans: [ClosedRange<Double>] = []
        var previous: LoadPoint?
        for point in points {
            defer { previous = point }
            guard point.isLimited else { continue }
            let start = max((previous?.at ?? point.at - 1) - latest, -LoadHistory.span)
            let end = point.at - latest
            // 与上一段相接时合并，底色才不会有接缝。
            if let last = spans.last, start <= last.upperBound {
                spans[spans.count - 1] = last.lowerBound...end
            } else {
                spans.append(start...end)
            }
        }
        return spans
    }
}

extension LoadPoint {
    /// CPU 之和，写成可选值，与 GPU 用同一种键路径。
    var cpuValue: Double? { cpu }
}
