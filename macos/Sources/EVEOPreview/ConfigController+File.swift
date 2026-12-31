// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「配置方案」页里「配置文件」一节的操作与状态（docs/design-config-location.md 第 3、4 节）：
// 迁移、恢复默认位置、覆盖改坏的文件。规则都在 Core 的 ConfigSession，这里只接上结果。
// 对应 Windows 版 eveo-app 的 app/config_file.rs。

import Foundation
import EVEOPreviewCore

/// 上一次操作的结果。
enum ConfigFileOutcome: Equatable {
    /// 已迁移到这个文件。
    case moved(String)
    /// 已改用这个文件里的配置。
    case switched(String)
    /// 改坏的文件另存成了这个文件。
    case brokenCopyKept(String)
    /// 没有迁移。
    case moveFailed(ConfigMoveError)
}

/// 配置文件的问题，显示在设置窗口顶部。
enum ConfigFileNotice: Equatable {
    /// 自选文件夹里的配置文件不在；`runningDefault` 的含义与 `newer` 相同。
    case missing(String, runningDefault: Bool)
    /// 被改坏了，关联值是解析器的说明。
    case invalid(String)
    /// 来自更新的版本；`runningDefault` 表示启动时就没读到，现在用的是默认设置。
    case newer(found: Int, supported: Int, runningDefault: Bool)
    /// 启动时读不了。
    case loadFailed(ConfigError)
    /// 保存失败，会自动重试。
    case saveFailed(ConfigError)
    /// 启动时文件已损坏，隔离到了关联值这个位置。
    case quarantined(String)
}

/// 设置窗口显示「配置文件」一节要的全部内容。
struct ConfigFileStatus: Equatable {
    /// 配置文件的位置。
    var fileURL: URL
    /// 位置的种类：固定的不能迁移，自选的可以恢复默认。
    var kind: ConfigLocation.Kind
    /// 可以用当前设置覆盖文件。没有读到过配置时不行：当前设置只是默认值。
    var canOverwrite: Bool
    /// 选中的文件夹里已有配置，等用户选。
    var conflictFolder: String?
    /// 问题。
    var notice: ConfigFileNotice?
    /// 上一次操作的结果。
    var outcome: ConfigFileOutcome?
}

extension ConfigController {
    /// 现在的状态。
    var fileStatus: ConfigFileStatus {
        ConfigFileStatus(fileURL: fileURL, kind: session.location.kind, canOverwrite: isLoaded,
                         conflictFolder: conflict?.folder.path, notice: fileNotice, outcome: outcome)
    }

    /// 问题：先看文件的状态，再看写盘，最后是启动时的隔离。
    private var fileNotice: ConfigFileNotice? {
        switch session.state {
        case .ready:
            break
        case .missing:
            return .missing(fileURL.path, runningDefault: !isLoaded)
        case .invalid(let detail):
            return .invalid(detail)
        case .newer(let found, let supported):
            return .newer(found: found, supported: supported, runningDefault: !isLoaded)
        case .unreadable(let error):
            return .loadFailed(error)
        }
        if let saveError { return .saveFailed(saveError) }
        return quarantinedPath.map(ConfigFileNotice.quarantined)
    }

    /// 没读到配置时的错误，供问题报告取类别名；已经读到时为 nil。
    var loadError: ConfigError? {
        guard !isLoaded else { return nil }
        switch session.state {
        case .ready: return nil
        case .missing: return .ioFailure(.read, path: fileURL.path, reason: "missing")
        case .invalid(let detail): return .encodingFailure(detail)
        case .newer(let found, let supported): return .newerSchema(found: found, supported: supported)
        case .unreadable(let error): return error
        }
    }

    // MARK: - 迁移

    /// 迁移到用户选的文件夹。
    func moveFile(toFolder folder: URL) {
        guard let rules = session.rules else { return }
        moveFile(to: rules.classify(folder), resolution: .ask)
    }

    /// 移回默认文件夹。
    func restoreDefaultLocation() {
        guard let rules = session.rules else { return }
        moveFile(to: rules.standardLocation, resolution: .ask)
    }

    /// 选中的文件夹里已有配置时，用户做了选择。
    func resolveConflict(_ resolution: ConfigMoveResolution) {
        guard let target = conflict else { return }
        moveFile(to: target, resolution: resolution)
    }

    /// 取消迁移。
    func cancelConflict() {
        conflict = nil
        onFileStatusChange?()
    }

    /// 用当前设置覆盖改坏的文件，原文件另存一份。
    func overwriteBrokenFile() {
        handle(session.overwriteInvalid(config))
    }

    /// 迁移到一个位置。
    private func moveFile(to target: ConfigLocation, resolution: ConfigMoveResolution) {
        conflict = nil
        outcome = nil
        // 先保存：可能因此读入外部改动，迁移的就是读入后的配置。保存失败也继续，迁走正是一种解决办法。
        saveNow()
        do {
            switch try session.move(to: target, resolution: resolution, config: config) {
            case .alreadyThere:
                break
            case .conflict:
                conflict = target
            case .moved:
                relocated(to: target)
                outcome = .moved(target.fileURL.path)
            case .switched(let found):
                relocated(to: target)
                outcome = .switched(target.fileURL.path)
                adopt(found)
            }
        } catch {
            log.error("没有迁移配置：\(Self.logReason(error), privacy: .public)")
            outcome = .moveFailed(error)
        }
        onFileStatusChange?()
    }

    /// 位置换好之后：清掉旧位置的提示，改看新位置的文件。
    private func relocated(to target: ConfigLocation) {
        log.info("配置已迁移：\(target.kind.rawValue, privacy: .public)，\(target.folder.path, privacy: .public)")
        saveError = nil
        quarantinedPath = nil
        watch()
    }

    /// 写进日志的原因。解析器的说明可能带出文件里的内容，不写。
    private static func logReason(_ error: ConfigMoveError) -> String {
        switch error {
        case .foreign: return "目标里的文件不是本应用的"
        case .invalid: return "目标里的配置读不懂"
        case .newer(let found, _): return "目标里的配置版本是 \(found)，太新"
        case .file(let error): return String(describing: error)
        }
    }
}
