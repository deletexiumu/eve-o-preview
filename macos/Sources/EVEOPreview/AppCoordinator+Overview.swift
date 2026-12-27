// SPDX-License-Identifier: GPL-3.0-or-later
//
// 协调器的自带总览部分（docs/design-overview-pack.md 第 5 节）：决定什么时候核对总览文件夹。
//
// 第一次读「文稿」时系统会弹权限提示，而且没有办法先问是否已经允许。所以启动时只在已经得到过权限的情况下
// 自动核对（D6），其他情况等用户打开「总览」页，提示这时才出现，用户知道是为了什么。

import AppKit
import EVEOPreviewCore

extension AppCoordinator {
    /// 启动时调用：接上回调，不会弹权限提示时核对一次。
    func startOverview() {
        overview.onReport = { [weak self] request, report in
            // 读到过这个文件夹，说明它所在位置的权限已经给了，以后启动时可以直接核对。
            guard report.reachedFolder else { return }
            self?.state.update { $0.overviewDirectoryUsed = request.eveDirectory }
        }
        if mayReadSilently { checkOverview() }
    }

    /// 核对一次，需要时放入。打开「总览」页与从别的应用回到这一页时也由视图模型调用。
    func checkOverview() {
        guard !isStopped else { return }
        overview.check(overviewRequest)
    }

    /// 配置变化时调用：开关或日志目录变了才核对。这次运行已经读过同一个文件夹时，权限提示不会再出现。
    func overviewSettingsDidChange() {
        let request = overviewRequest
        guard overview.requested != request else { return }
        if overview.requested?.eveDirectory == request.eveDirectory || mayReadSilently { checkOverview() }
    }

    /// 总览文件夹，显示在页上。
    var overviewFolder: URL {
        URL(fileURLWithPath: overviewRequest.eveDirectory, isDirectory: true)
            .appendingPathComponent(OverviewRules.overviewFolderName, isDirectory: true)
    }

    /// 按当前配置建一个核对请求。只拼路径，不碰磁盘。
    private var overviewRequest: OverviewRequest {
        let general = config.config.general
        let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first?.path
            ?? NSHomeDirectory() + "/Documents"
        return OverviewRequest(eveDirectory: OverviewRules.eveDirectory(configured: configuredLogDirectory,
                                                                     documents: documents),
                               enabled: general.installOverview)
    }

    /// 设置的日志目录，去掉空白、展开 `~`；没有设置时为 nil。
    private var configuredLogDirectory: String? {
        let text = config.config.general.eveLogDirectory?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return text.isEmpty ? nil : (text as NSString).expandingTildeInPath
    }

    /// 读 `EVE` 文件夹不会弹出新的权限提示：以前成功读过同一个文件夹；或者有功能要读日志，而日志就在这个
    /// `EVE` 文件夹里，那些功能启动时本来就要读它。日志在别处时，日志功能开着不能说明有这里的权限。
    private var mayReadSilently: Bool {
        let directory = overviewRequest.eveDirectory
        if state.state.overviewDirectoryUsed == directory { return true }
        let readsLogs = profile.combatAlert.enabled || profile.combatStats.enabled
            || profile.intel.enabled || profile.translation.enabled
        let logsAreInside = configuredLogDirectory?.hasPrefix(directory + "/") ?? true
        return readsLogs && logsAreInside
    }
}
