// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「配置方案」页里的「配置文件」一节：编辑、在访达中显示、放到其他文件夹、恢复默认位置
// （docs/design-config-location.md 第 1、3 节），以及相关的视图模型动作与文字。
// 配置文件出问题时的提示在设置窗口顶部，各页都看得到：这时改动可能没有保存，只放在本页上容易漏看。

import AppKit
import SwiftUI
import UniformTypeIdentifiers
import EVEOPreviewCore

/// 「配置文件」一节。
struct ConfigFileSection: View {
    /// 视图模型。
    let model: SettingsViewModel

    var body: some View {
        let status = model.configFile
        Section(L10n.settings.configFile) {
            // 现在的位置。路径可能很长，能选中复制。
            LabeledContent {
                Button(L10n.settings.revealConfig) { model.revealConfigFile() }
            } label: {
                Text(verbatim: status.fileURL.lastPathComponent)
                Text(verbatim: status.fileURL.path).textSelection(.enabled)
            }
            row(L10n.configFile.edit, L10n.configFile.editHelp, button: L10n.configFile.edit) {
                model.editConfigFile()
            }
            // 环境变量或演示模式指定的文件不能迁移，不显示下面几行。
            if status.kind != .fixed {
                row(L10n.configFile.chooseFolder, L10n.configFile.chooseFolderHelp,
                    button: L10n.configFile.chooseButton) { model.chooseConfigFolder() }
            }
            // 只在不在默认位置时才有得恢复。
            if status.kind == .custom {
                row(L10n.configFile.restoreDefault, L10n.configFile.restoreDefaultHelp,
                    button: L10n.configFile.restoreButton) { model.coordinator.config.restoreDefaultLocation() }
            }
            // 要用户选的与上一次的结果放在最下面，紧挨着刚按过的按钮。
            if let folder = status.conflictFolder { conflictRow(folder) }
            if let outcome = status.outcome { outcomeText(outcome) }
        }
    }

    /// 一行：标题、说明与右侧的按钮。
    private func row(_ title: String, _ help: String, button: String,
                     action: @escaping () -> Void) -> some View {
        LabeledContent {
            Button(button, action: action)
        } label: {
            Text(title)
            Text(help)
        }
    }

    /// 选中的文件夹里已有配置：说明与三个按钮。文字与按钮分两行，长语言也放得下。
    private func conflictRow(_ folder: String) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Label(L10n.configFile.conflict(folder), systemImage: "exclamationmark.triangle.fill")
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button(L10n.settings.cancel) { model.coordinator.config.cancelConflict() }
                if model.configFile.canOverwrite {
                    Button(L10n.configFile.overwrite) { model.coordinator.config.resolveConflict(.overwrite) }
                }
                // 使用已有的不会丢东西，作主按钮。
                Button(L10n.configFile.useExisting) { model.coordinator.config.resolveConflict(.useExisting) }
                    .buttonStyle(.borderedProminent)
            }
        }
    }

    /// 上一次操作的结果；失败时用提醒的颜色。
    private func outcomeText(_ outcome: ConfigFileOutcome) -> some View {
        var isFailure = false
        if case .moveFailed = outcome { isFailure = true }
        return Text(SettingsViewModel.text(for: outcome))
            .font(.caption)
            .foregroundStyle(isFailure ? Color.orange : Color.secondary)
            .fixedSize(horizontal: false, vertical: true)
            .textSelection(.enabled)
    }
}

// MARK: - 动作

extension SettingsViewModel {
    /// 用系统默认的文本编辑器打开配置文件。
    ///
    /// 不用文件类型对应的默认应用：JSON 常常关联到 Xcode 之类很重的程序，或者没有关联。
    func editConfigFile() {
        // 先把等待中的改动写下来，编辑器里看到的才是现在的设置。
        coordinator.config.saveNow()
        let url = configFile.fileURL
        guard FileManager.default.fileExists(atPath: url.path),
              let editor = NSWorkspace.shared.urlForApplication(toOpen: .plainText) else {
            // 文件不在（移动硬盘没接）时没有可编辑的，改为打开最近的文件夹。
            revealConfigFile()
            return
        }
        NSWorkspace.shared.open([url], withApplicationAt: editor, configuration: NSWorkspace.OpenConfiguration())
    }

    /// 在访达中显示配置文件；文件不在时打开最近的还在的文件夹。不新建文件夹：
    /// 移动硬盘没接时，在原来的挂载点上建出一个，之后硬盘会挂到别的名字上。
    func revealConfigFile() {
        var url = configFile.fileURL
        let manager = FileManager.default
        if manager.fileExists(atPath: url.path) {
            NSWorkspace.shared.activateFileViewerSelecting([url])
            return
        }
        while !manager.fileExists(atPath: url.path), url.path != "/" {
            url.deleteLastPathComponent()
        }
        NSWorkspace.shared.open(url)
    }

    /// 选择一个文件夹，把配置文件放过去。
    func chooseConfigFolder() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.canCreateDirectories = true
        panel.message = L10n.configFile.chooseFolder
        guard panel.runModal() == .OK, let folder = panel.url else { return }
        coordinator.config.moveFile(toFolder: folder)
    }

    // MARK: - 文字

    /// 窗口顶部的提示；没有问题时为 nil。
    var configNotice: String? {
        guard let notice = configFile.notice else { return nil }
        switch notice {
        case .missing(let path, let runningDefault):
            return runningDefault ? L10n.configFile.missingNotice(path) : L10n.configFile.missingHeldNotice(path)
        case .invalid(let detail):
            return L10n.configFile.invalidNotice(detail)
        case .newer(let found, let supported, let runningDefault):
            // 两句的区别是现在用的是默认设置还是原来的设置。
            return runningDefault ? L10n.settings.newerSchemaNotice(found: found, supported: supported)
                : L10n.configFile.newerNotice(found: found, supported: supported)
        case .loadFailed(let error):
            return L10n.settings.loadFailedNotice(Self.text(for: error))
        case .saveFailed(let error):
            return L10n.configFile.saveFailedNotice(Self.text(for: error))
        case .quarantined(let path):
            return L10n.settings.quarantinedNotice(path)
        }
    }

    /// 提示的问题能不能用「用当前设置覆盖」解决：只有改坏的文件可以。
    var canOverwriteConfigFile: Bool {
        if case .invalid = configFile.notice { return configFile.canOverwrite }
        return false
    }

    /// 上一次操作结果的说法。
    static func text(for outcome: ConfigFileOutcome) -> String {
        switch outcome {
        case .moved(let path): return L10n.configFile.moved(path)
        case .switched(let path): return L10n.configFile.switched(path)
        case .brokenCopyKept(let path): return L10n.configFile.brokenCopyKept(path)
        case .moveFailed(.foreign): return L10n.configFile.moveFailed(L10n.configFile.foreignFile)
        case .moveFailed(.invalid): return L10n.configFile.moveFailed(L10n.settings.configContentInvalid)
        case .moveFailed(.newer(let found, let supported)):
            return L10n.configFile.moveFailed(L10n.configFile.newerNotice(found: found, supported: supported))
        case .moveFailed(.file(let error)): return L10n.configFile.moveFailed(text(for: error))
        }
    }

    /// 读写失败的说法。Core 只给出步骤、路径与系统说明，文字由界面语言拼出。
    private static func text(for error: ConfigError) -> String {
        switch error {
        case .ioFailure(let operation, let path, let reason):
            return L10n.settings.configFileFailure(operation, path: path, reason: reason)
        case .newerSchema(let found, let supported):
            return L10n.configFile.newerNotice(found: found, supported: supported)
        case .encodingFailure:
            // 技术说明只写日志，界面用通用的说法。
            return L10n.settings.configContentInvalid
        }
    }
}
