// SPDX-License-Identifier: GPL-3.0-or-later
//
// 配置的持有者（架构文档 5.2 节、7.2 节）：读入配置、接受修改、延迟写盘、通知变化，并换上外部改动。
// 读写与迁移的规则都在 Core 的 ConfigSession（docs/design-config-location.md），这里管计时与看文件的后台队列；
// 设置窗口用的操作（迁移、覆盖）在 ConfigController+File.swift。
//
// - 每次修改后经 ConfigValidator 校验，再通知观察者，最后安排 0.5 秒后写盘；连续修改合并成一次写盘。
// - 退出前调用 flush() 立即写盘。
// - 没有读到配置时（文件来自更新的版本、读文件出错、自选文件夹不在等）用默认配置运行、不写盘，
//   避免用默认值覆盖用户的文件；文件恢复后自动读入，之后照常写盘。设置窗口据 fileStatus 显示提示。

import Foundation
import EVEOPreviewCore
import os

/// 配置的持有者。全部方法在主线程调用。
@MainActor
final class ConfigController {
    /// 配置变化的回调，参数是变化前与变化后的配置。
    typealias Observer = @MainActor (_ old: AppConfig, _ new: AppConfig) -> Void

    /// 当前配置，总是经过 `ConfigValidator.normalized`。
    private(set) var config: AppConfig
    /// 启动时读配置的警告，供设置窗口提示。
    let warnings: [ConfigWarning]
    /// 配置文件的位置。
    var fileURL: URL { session.fileURL }
    /// 内存里的配置是不是从文件来的。为假时用的是默认设置，不会写盘。
    var isLoaded: Bool { session.isLoaded }

    /// 读写、外部改动与迁移的规则。
    var session: ConfigSession
    /// 启动时文件已损坏，隔离到了这个位置；迁移后清掉，它说的是原来的文件夹。
    var quarantinedPath: String?
    /// 最近一次写盘失败的原因；写成功后清掉。
    var saveError: ConfigError?
    /// 等用户决定的迁移目标：那里已有配置。
    var conflict: ConfigLocation?
    /// 上一次迁移或覆盖的结果。
    var outcome: ConfigFileOutcome?
    /// 文件的状态变了（或可能变了）时调用，设置窗口据此刷新。
    var onFileStatusChange: (@MainActor () -> Void)?

    private var observers: [Observer] = []
    private var pendingSave: Task<Void, Never>?
    /// 后台看着现在这个文件。
    private var watcher: ConfigFileWatcher?
    /// 看文件的对象换过几次；换掉之后才送到的旧内容据此丢弃。
    private var watchGeneration = 0
    let log = AppLog.logger("Config")

    /// 写盘的延迟。
    static let saveDelay: Duration = .milliseconds(500)
    /// 写盘失败后多久重试。
    static let retryDelay: Duration = .seconds(5)

    /// 用启动时读入的结果建，并开始看文件。
    init(_ opened: OpenedConfig) {
        session = opened.session
        config = opened.config
        warnings = opened.warnings
        for case .corruptFileQuarantined(let path) in opened.warnings { quarantinedPath = path }
        logState()
        watch()
    }

    /// 注册变化回调。回调在配置变化后调用，按注册顺序。
    func addObserver(_ observer: @escaping Observer) {
        observers.append(observer)
    }

    /// 修改配置。修改后校验、通知观察者并安排写盘；内容没变时什么也不做。
    func update(_ body: (inout AppConfig) -> Void) {
        var draft = config
        body(&draft)
        let normalized = ConfigValidator.normalized(draft)
        guard normalized.config != config else { return }
        if !normalized.clamped.isEmpty {
            // 字段路径里可能有角色名（如 layouts[角色名]），按 .private 记录。
            log.debug("修改后有字段被夹回范围：\(normalized.clamped.joined(separator: ", "), privacy: .private)")
        }
        replace(with: normalized.config)
        scheduleSave()
    }

    /// 修改当前配置方案，是 `update` 的简写。
    func updateActiveProfile(_ body: (inout Profile) -> Void) {
        update { $0.updateActiveProfile(body) }
    }

    /// 换上别处来的配置（外部改动，或迁移目标里已有的）。不安排写盘：它就是从文件里来的。
    func adopt(_ new: AppConfig) {
        log.info("读入了配置文件里的改动")
        // 写盘失败的提示说的是旧内容，已经不用写了。
        saveError = nil
        if new != config { replace(with: new) }
    }

    /// 换掉配置并通知观察者。
    private func replace(with new: AppConfig) {
        let old = config
        config = new
        for observer in observers {
            observer(old, new)
        }
    }

    // MARK: - 写盘

    /// 立即写盘，取消等待中的延迟写盘。退出或重新启动前调用。
    /// 这时发现的外部改动不用换上，留给下次启动读。
    func flush() {
        pendingSave?.cancel()
        pendingSave = nil
        var outcome = session.save(config)
        // 刚发现文件读不懂时会先等一等；要退出了，没有下一次，当场再试。
        if outcome == .held { outcome = session.save(config) }
        if case .failed(let error) = outcome { logSaveFailure(error) }
    }

    /// 立即保存等待中的改动，文件已被改过时换上它。编辑与迁移之前调用。
    func saveNow() {
        pendingSave?.cancel()
        pendingSave = nil
        handle(session.save(config))
    }

    /// 安排一次延迟写盘；已有等待中的写盘时先取消它，使连续修改只写一次。
    private func scheduleSave(after delay: Duration = ConfigController.saveDelay) {
        pendingSave?.cancel()
        pendingSave = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            self?.saveNow()
        }
    }

    /// 处理一次保存的结果。
    func handle(_ result: ConfigSaveOutcome) {
        switch result {
        case .unchanged:
            break
        case .held:
            // 不能写时状态已经变了，由提示说明；文件恢复后由后台送来的内容接着处理。
            log.debug("配置文件现在不能写，改动先留在内存里")
        case .saved(let brokenCopy):
            log.debug("配置已保存")
            saveError = nil
            if let brokenCopy {
                log.notice("配置文件被改坏了，原文件另存为 \(brokenCopy.lastPathComponent, privacy: .public)")
                outcome = .brokenCopyKept(brokenCopy.path)
            }
        case .adopted(let external):
            adopt(external)
        case .failed(let error):
            logSaveFailure(error)
            saveError = error
            scheduleSave(after: ConfigController.retryDelay)
        }
        onFileStatusChange?()
    }

    /// 记下写盘失败的原因。
    private func logSaveFailure(_ error: ConfigError) {
        log.error("写配置失败：\(String(describing: error), privacy: .public)")
    }

    // MARK: - 外部改动

    /// 开始看现在位置上的文件；迁移后再调用一次，换掉原来的。
    func watch() {
        watchGeneration += 1
        let generation = watchGeneration
        watcher = ConfigFileWatcher(url: session.fileURL, writes: session.writes) { [weak self] change in
            Task { @MainActor in self?.fileChanged(change, generation: generation) }
        }
    }

    /// 后台读到了文件的内容。
    private func fileChanged(_ change: ConfigFileChange, generation: Int) {
        guard generation == watchGeneration else { return }
        let before = session.state
        let external = session.external(change.data, writes: change.writes)
        if session.state != before { logState() }
        if let external {
            adopt(external)
        } else if session.isDirty(config) {
            // 文件恢复了（自选文件夹又连上、改坏的改回了原样）：补上这期间没能写的改动。
            scheduleSave()
        }
        onFileStatusChange?()
    }

    /// 文件的状态记一行日志；正常时不记。解析器的说明可能带出文件里的内容（如角色名），只显示在界面上。
    private func logState() {
        switch session.state {
        case .ready:
            break
        case .missing:
            log.notice("自选文件夹里没有配置文件，等它出现；这之前不写盘")
        case .invalid:
            log.notice("配置文件内容有错误，没有读入")
        case .newer(let found, let supported):
            log.notice("配置文件的版本 \(found) 比支持的 \(supported) 新，没有读入")
        case .unreadable(let error):
            log.error("读配置失败，暂不写盘：\(String(describing: error), privacy: .public)")
        }
    }
}

// MARK: - 一次性默认值

extension ConfigController {
    /// 启动时把还没补过的一次性默认值（`OneTimeDefaults`）补进配置，补过的项记进 `state.json`。
    ///
    /// 没有读到配置时什么也不做，也不记下：等启动时能读到配置的那次再补。
    /// 要在建协调器之前调用，这样第一次规划热键时就带上新默认值。
    func applyOneTimeDefaults(state: StateController) {
        guard isLoaded else { return }
        let pending = OneTimeDefaults.pending(applied: state.state.appliedDefaults)
        guard !pending.isEmpty else { return }
        update { $0 = OneTimeDefaults.apply(pending, to: $0) }
        state.update { $0.appliedDefaults += pending }
        log.info("已补上一次性默认值：\(pending.joined(separator: ", "), privacy: .public)")
    }
}
