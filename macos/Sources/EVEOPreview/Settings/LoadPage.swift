// SPDX-License-Identifier: GPL-3.0-or-later
//
// 设置窗口的「帧率与负载」页（docs/design-fps-limit.md 第 6 节），从上到下三组：
// 限制（开关、后台帧率、显示器刷新率、状态）、实时负载（两条曲线与每个客户端一行）、限制前后对比。
// 状态与动作都在 FrameLimitController；曲线在 LoadChart.swift。

import SwiftUI
import EVEOPreviewCore

/// 「帧率与负载」页。
struct LoadPage: View {
    /// 视图模型。
    let model: SettingsViewModel

    /// 限帧与负载的总控，直接观察它的状态。
    private var controller: FrameLimitController { model.coordinator.frameLimit }

    var body: some View {
        Form {
            limitSection
            liveSection
            compareSection
        }
        .formStyle(.grouped)
    }

    // MARK: - 限制

    /// 开关、后台帧率、刷新率与状态。对比进行中时整组不能改，否则前后测的不是同一个设置。
    private var limitSection: some View {
        Section {
            Toggle(isOn: model.framePacingBinding(\.enabled)) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(L10n.load.paceToggle)
                    caption(L10n.load.paceHelp)
                }
            }
            SliderRow(label: L10n.load.paceFPS, value: backgroundFPS, range: Self.fpsRange,
                      format: { "\(Int($0)) FPS" })
            VStack(alignment: .leading, spacing: 2) {
                Picker(L10n.load.displayRate, selection: model.framePacingBinding(\.displayHz)) {
                    Text(L10n.load.displayUnchanged).tag(0)
                    ForEach(rates, id: \.self) { Text("\($0) Hz").tag($0) }
                }
                caption(L10n.load.displayHelp)
            }
            if let status = statusText {
                Label {
                    Text(status).fixedSize(horizontal: false, vertical: true)
                } icon: {
                    Image(systemName: statusSymbol).foregroundStyle(controller.status == .failed ? .orange : .secondary)
                }
                .font(.callout)
            }
        } header: {
            // 页头与分组标题放进同一个竖排：写成两个并列的视图或空的分组时，标题会变成小号灰字贴在副标题下面。
            VStack(alignment: .leading, spacing: 20) {
                PageHeader(title: L10n.load.pageTitle, subtitle: L10n.load.pageSubtitle)
                Text(L10n.load.limitHeader)
            }
        }
        .disabled(controller.comparison != nil)
    }

    /// 滑块的范围。
    private static let fpsRange = Double(FramePacingSettings.backgroundRange.lowerBound)
        ... Double(FramePacingSettings.backgroundRange.upperBound)

    /// 后台帧率在滑块上是小数。
    private var backgroundFPS: Binding<Double> {
        let fps = model.framePacingBinding(\.backgroundFPS)
        return Binding(get: { Double(fps.wrappedValue) }, set: { fps.wrappedValue = Int($0.rounded()) })
    }

    /// 能选的刷新率。配置里的值此刻选不了时（换了显示器）也列出来，下拉框才不会是空的。
    private var rates: [Int] {
        let current = model.framePacing.displayHz
        let known = controller.availableRates
        return current == 0 || known.contains(current) ? known : (known + [current]).sorted(by: >)
    }

    /// 状态行；开关关着时不显示。
    private var statusText: String? {
        switch controller.status {
        case .off: return nil
        case .noClients: return L10n.load.statusNoClients
        case .nothingToLimit: return L10n.load.statusNothingToLimit
        case .failed: return L10n.load.statusFailed
        case .limiting:
            let text = L10n.load.statusLimiting(controller.limited.count)
            return controller.isAtFloor ? "\(text) \(L10n.load.statusAtFloor)" : text
        }
    }

    /// 状态行的图标。
    private var statusSymbol: String {
        switch controller.status {
        case .failed: return "exclamationmark.triangle.fill"
        case .limiting: return "tortoise.fill"
        default: return "info.circle"
        }
    }

    // MARK: - 实时负载

    /// 两条曲线与每个客户端的占用。
    private var liveSection: some View {
        Section {
            if model.clients.isEmpty {
                Text(L10n.load.noClients).foregroundStyle(.secondary)
            } else if controller.history.points.isEmpty {
                Text(L10n.load.collecting).foregroundStyle(.secondary)
            } else {
                HStack(alignment: .top, spacing: 20) {
                    LoadChart(title: L10n.load.cpuTotal, points: controller.history.points, value: \.cpuValue)
                    LoadChart(title: L10n.load.gpuTotal, points: controller.history.points, value: \.gpu)
                }
                .padding(.vertical, 4)
                clientTable
            }
        } header: {
            Text(L10n.load.liveHeader)
        } footer: {
            if !model.clients.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Text(L10n.load.chartNote)
                    Text(L10n.load.fpsNote)
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                // 说明只有一两行时，分组表单会把它靠右放。
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    /// 每个客户端一行，最后是合计。
    private var clientTable: some View {
        Grid(alignment: .trailing, horizontalSpacing: 20, verticalSpacing: 8) {
            GridRow {
                Text(L10n.load.columnClient).gridColumnAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
                Text("FPS")
                Text("CPU")
                Text("GPU")
                Text(L10n.load.columnMemory)
            }
            .font(.caption)
            .foregroundStyle(.secondary)
            ForEach(model.clients) { client in
                let sample = controller.samples[client.pid]
                GridRow {
                    clientName(client).frame(maxWidth: .infinity, alignment: .leading)
                    Text(LoadFormat.fps(sample?.fps))
                    Text(LoadFormat.percent(sample?.cpu))
                    Text(LoadFormat.percent(sample?.gpu))
                    Text(LoadFormat.memory(sample?.memoryBytes))
                }
            }
            if model.clients.count > 1 {
                let total = controller.samples.isEmpty ? nil : LoadSample.total(controller.samples.values)
                Divider()
                GridRow {
                    Text(L10n.load.total).frame(maxWidth: .infinity, alignment: .leading)
                    Text("")
                    Text(LoadFormat.percent(total?.cpu))
                    Text(LoadFormat.percent(total?.gpu))
                    Text(LoadFormat.memory(total?.memoryBytes))
                }
                .fontWeight(.semibold)
            }
        }
        .monospacedDigit()
    }

    /// 客户端的名字；正在受限的后面加一个小标签。
    private func clientName(_ client: EVEClient) -> some View {
        HStack(spacing: 6) {
            Text(Self.name(of: client)).lineLimit(1).truncationMode(.middle)
            if controller.limited.contains(client.pid) {
                Text(L10n.load.limitedBadge)
                    .font(.caption2)
                    .padding(.horizontal, 5)
                    .padding(.vertical, 1)
                    .background(.quaternary, in: Capsule())
            }
        }
    }

    /// 客户端的名字，与缩略图标题的写法相同。
    static func name(of client: EVEClient) -> String {
        TitleParser.title(for: client.identity, pid: client.pid)
    }

    // MARK: - 对比

    /// 按钮、进度与结果。
    private var compareSection: some View {
        Section(L10n.load.compareHeader) {
            if let comparison = controller.comparison {
                HStack(spacing: 12) {
                    ProgressView(value: controller.comparisonFraction) {
                        Text(Self.phaseText(comparison.phase))
                    }
                    Button(L10n.load.compareCancel) { controller.cancelComparison() }
                }
            } else {
                HStack(spacing: 12) {
                    caption(controller.canCompare || model.clients.isEmpty
                        ? L10n.load.compareHelp : L10n.load.compareNeedsBackground)
                    Spacer()
                    Button(L10n.load.compareStart) { controller.startComparison() }
                        .disabled(!controller.canCompare)
                }
                if let reason = controller.abortReason {
                    Label(Self.abortText(reason), systemImage: "info.circle").foregroundStyle(.secondary)
                }
                if let outcome = controller.outcome {
                    LoadOutcomeTable(outcome: outcome, clients: model.clients)
                }
            }
        }
    }

    /// 进度的说明。
    private static func phaseText(_ phase: LoadComparison.Phase) -> String {
        switch phase {
        case .settleBefore: return L10n.load.phaseSettleBefore
        case .before: return L10n.load.phaseBefore
        case .settleAfter: return L10n.load.phaseSettleAfter
        case .after: return L10n.load.phaseAfter
        }
    }

    /// 中止的说明。
    private static func abortText(_ reason: LoadComparison.AbortReason) -> String {
        switch reason {
        case .cancelled: return L10n.load.abortCancelled
        case .clientsChanged: return L10n.load.abortClientsChanged
        case .activeChanged: return L10n.load.abortActiveChanged
        case .notApplied: return L10n.load.abortNotApplied
        }
    }

    /// 控件下方的小字说明。
    private func caption(_ text: String) -> some View {
        Text(text).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
    }
}

/// 对比的结果：先是合计的 CPU 与 GPU，再是每个客户端。每项给出限制前、限制后与变化率。
struct LoadOutcomeTable: View {
    /// 结果。
    let outcome: LoadComparison.Outcome
    /// 在线客户端，用来显示名字；测完后退出的客户端只显示 PID。
    let clients: [EVEClient]

    var body: some View {
        Grid(alignment: .trailing, horizontalSpacing: 20, verticalSpacing: 8) {
            GridRow {
                Text(L10n.load.columnClient).gridColumnAlignment(.leading).frame(maxWidth: .infinity, alignment: .leading)
                Text("")
                Text(L10n.load.resultBefore)
                Text(L10n.load.resultAfter)
                Text(L10n.load.resultChange)
            }
            .font(.caption)
            .foregroundStyle(.secondary)
            rows(name: L10n.load.total, pair: outcome.total).fontWeight(.semibold)
            ForEach(outcome.clients.keys.sorted(), id: \.self) { pid in
                if let pair = outcome.clients[pid] {
                    Divider()
                    rows(name: name(of: pid), pair: pair)
                }
            }
        }
        .monospacedDigit()
    }

    /// 一个客户端的几行：CPU、GPU，测得到时还有帧率。名字只写在第一行。
    @ViewBuilder private func rows(name: String, pair: LoadComparison.Pair) -> some View {
        row(name, "CPU", pair.before.cpu, pair.after.cpu, LoadFormat.percent)
        if pair.before.gpu != nil || pair.after.gpu != nil {
            row("", "GPU", pair.before.gpu, pair.after.gpu, LoadFormat.percent)
        }
        if pair.before.fps != nil || pair.after.fps != nil {
            row("", "FPS", pair.before.fps, pair.after.fps, LoadFormat.fps)
        }
    }

    /// 一行：项目、前、后、变化率。
    private func row(_ name: String, _ item: String, _ before: Double?, _ after: Double?,
                     _ format: (Double?) -> String) -> some View {
        GridRow {
            Text(name).lineLimit(1).truncationMode(.middle).frame(maxWidth: .infinity, alignment: .leading)
            Text(item).foregroundStyle(.secondary)
            Text(format(before))
            Text(format(after))
            Text(LoadFormat.change(LoadComparison.change(from: before, to: after)))
        }
    }

    /// 按 PID 找名字。
    private func name(of pid: Int32) -> String {
        clients.first { $0.pid == pid }.map(LoadPage.name(of:)) ?? "PID \(pid)"
    }
}

/// 数值的写法。读不到时一律写「—」。
enum LoadFormat {
    /// 读不到时的占位。
    static let missing = "—"

    /// 占用的百分比：不到 10 时保留一位小数。
    static func percent(_ value: Double?) -> String {
        guard let value else { return missing }
        return String(format: value < 9.95 ? "%.1f%%" : "%.0f%%", value)
    }

    /// 帧率。捕获流最多 60 帧，测满时实际可能更高。
    static func fps(_ value: Double?) -> String {
        guard let value else { return missing }
        return value >= 58 ? "60+" : String(format: "%.0f", value)
    }

    /// 内存，单位 GB。
    static func memory(_ bytes: UInt64?) -> String {
        guard let bytes else { return missing }
        return String(format: "%.1f GB", Double(bytes) / 1_073_741_824)
    }

    /// 变化率，带正负号；减号用数学减号，与加号等宽。
    static func change(_ value: Double?) -> String {
        guard let value else { return missing }
        let percent = Int((value * 100).rounded())
        if percent == 0 { return "0%" }
        return percent > 0 ? "+\(percent)%" : "−\(-percent)%"
    }
}
