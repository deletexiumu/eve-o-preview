// SPDX-License-Identifier: GPL-3.0-or-later
//
// 设置窗口的「总览」页（docs/design-overview-pack.md 第 6 节），对应 Windows 的 overview.slint，从上到下三组：
// 自带的两份总览（开关、状态、文件夹）、在游戏里导入的步骤、十个标签什么时候用。
// 总览与标签的名字取自清单，游戏里就是这个名字，不随界面语言变；说明取自文字表，按顺序对应。

import AppKit
import SwiftUI
import EVEOPreviewCore

/// 「总览」页。
struct OverviewPage: View {
    /// 视图模型。
    let model: SettingsViewModel

    /// 自带总览的总控，直接观察它的状态。
    private var controller: OverviewController { model.coordinator.overview }

    var body: some View {
        let strings = L10n.overview
        Form {
            packSection(strings)
            importSection(strings)
            tabSection(strings)
        }
        .formStyle(.grouped)
    }

    // MARK: - 自带的总览

    /// 开关、两份总览、状态与文件夹。
    private func packSection(_ strings: any OverviewStrings) -> some View {
        Section {
            Toggle(isOn: model.generalBinding(\.installOverview)) {
                Text(strings.autoToggle)
                Text(strings.autoHelp)
            }
            rows(names: controller.manifest.packs.map(\.name), details: [strings.packSteady, strings.packFlashing])
            statusRow(strings)
            LabeledContent(strings.folderLabel) {
                VStack(alignment: .trailing, spacing: 6) {
                    Text(model.coordinator.overviewFolder.path)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                    Button(L10n.settings.revealConfig) { model.revealOverviewFolder() }
                }
            }
        } header: {
            PageHeader(title: strings.pageTitle, subtitle: strings.pageSubtitle)
        } footer: {
            Text(strings.version(controller.manifest.version)).foregroundStyle(.secondary)
        }
    }

    /// 状态；没有「文稿」的权限时多一行说明与「打开系统设置」按钮。
    @ViewBuilder
    private func statusRow(_ strings: any OverviewStrings) -> some View {
        let status = controller.report?.status
        VStack(alignment: .leading, spacing: 2) {
            Text(strings.statusLabel)
            Text(statusText(strings))
                .font(.callout)
                .foregroundStyle(status == nil || status == .current ? Color.secondary : Color.orange)
                .fixedSize(horizontal: false, vertical: true)
        }
        if status == .noAccess {
            NoticeBanner(text: L10n.combat.accessDeniedHelp)
            Button(L10n.combat.openSystemSettings) { model.openFilesAndFoldersSettings() }
        }
    }

    /// 状态的说明。
    private func statusText(_ strings: any OverviewStrings) -> String {
        guard let report = controller.report else { return strings.statusChecking }
        switch report.status {
        case .current: return strings.statusCurrent
        case .missing: return strings.statusMissing
        case .outdated: return strings.statusOutdated
        case .modified: return strings.statusModified(report.name)
        case .noEVEFolder: return strings.statusNoFolder
        case .noAccess: return strings.statusNoAccess
        case .failed: return strings.statusFailed
        }
    }

    // MARK: - 导入与标签

    /// 导入步骤。应用不能替用户点游戏里的按钮，只能写清楚怎么做。
    private func importSection(_ strings: any OverviewStrings) -> some View {
        let steps = [strings.stepBackup, strings.stepReset, strings.stepImport, strings.stepRelog]
        return Section {
            ForEach(Array(steps.enumerated()), id: \.offset) { index, step in
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Text("\(index + 1)").foregroundStyle(.secondary).monospacedDigit()
                    Text(step).fixedSize(horizontal: false, vertical: true)
                }
            }
            // 说明放在最后一行，不用 footer：分组里只有 ForEach 时，macOS 会把最后一行与 footer 排在一起。
            Text(strings.importNote).font(.callout).foregroundStyle(.secondary)
        } header: {
            Text(strings.importHeader)
        }
    }

    /// 每个标签什么时候用。
    private func tabSection(_ strings: any OverviewStrings) -> some View {
        Section {
            rows(names: controller.manifest.tabs,
                 details: [strings.tabTravel, strings.tabSkirmish, strings.tabFleet, strings.tabTackle,
                           strings.tabCapital, strings.tabHostileLogi, strings.tabLogi, strings.tabPod,
                           strings.tabRatting, strings.tabSpecial])
            Text(strings.tabsNote).font(.callout).foregroundStyle(.secondary)
        } header: {
            Text(strings.tabsHeader)
        }
    }

    /// 名字加说明，一项一行；没有对应说明的名字照常显示。
    private func rows(names: [String], details: [String]) -> some View {
        ForEach(Array(names.enumerated()), id: \.offset) { index, name in
            VStack(alignment: .leading, spacing: 2) {
                Text(name)
                if details.indices.contains(index) {
                    Text(details[index])
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }
}

extension SettingsViewModel {
    /// 在访达中打开总览文件夹；还没建时打开最近的存在的上一级。
    ///
    /// 在后台线程找：第一次读「文稿」时系统弹权限提示，查文件会一直等到用户回答。演示模式不碰磁盘。
    func revealOverviewFolder() {
        guard !isFakeMode else { return }
        let target = coordinator.overviewFolder
        Task {
            let folder = await Task.detached {
                var folder = target
                while !FileManager.default.fileExists(atPath: folder.path), folder.path != "/" {
                    folder.deleteLastPathComponent()
                }
                return folder
            }.value
            NSWorkspace.shared.open(folder)
        }
    }
}
