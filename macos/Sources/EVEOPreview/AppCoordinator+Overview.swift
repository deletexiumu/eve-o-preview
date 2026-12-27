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
        overview.onReport = { [weak self] report in
            // 读到过总览文件夹，说明「文稿」的权限已经给了，以后启动时可以直接核对。
            guard report.reachedFolder else { return }
            self?.state.update { $0.overviewFolderUsed = true }
        }
        if mayReadDocumentsSilently { checkOverview() }
    }

    /// 核对一次，需要时放入。打开「总览」页与从别的应用回到这一页时也由视图模型调用。
    func checkOverview() {
        guard !isStopped else { return }
        overview.check(overviewRequest)
    }

    /// 配置变化时调用：开关或日志目录变了才核对。这次运行已经核对过时，权限提示不会再出现。
    func overviewSettingsDidChange() {
        guard overview.requested != overviewRequest else { return }
        if overview.requested != nil || mayReadDocumentsSilently { checkOverview() }
    }

    /// 总览文件夹，显示在页上。
    var overviewFolder: URL {
        URL(fileURLWithPath: overviewRequest.eveDirectory, isDirectory: true)
            .appendingPathComponent(OverviewRules.overviewFolderName, isDirectory: true)
    }

    /// 按当前配置建一个核对请求。只拼路径，不碰磁盘。
    private var overviewRequest: OverviewRequest {
        let general = config.config.general
        let configured = general.eveLogDirectory.map {
            ($0.trimmingCharacters(in: .whitespacesAndNewlines) as NSString).expandingTildeInPath
        }
        let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first?.path
            ?? NSHomeDirectory() + "/Documents"
        return OverviewRequest(eveDirectory: OverviewRules.eveDirectory(configured: configured, documents: documents),
                               enabled: general.installOverview)
    }

    /// 读「文稿」不会弹出新的权限提示：以前成功读过总览文件夹；或者日志在自动位置，而且有功能要读日志，
    /// 那些功能启动时本来就要读「文稿/EVE」。日志目录在别处时，日志功能开着不能说明有「文稿」的权限。
    private var mayReadDocumentsSilently: Bool {
        if state.state.overviewFolderUsed { return true }
        let readsLogs = profile.combatAlert.enabled || profile.combatStats.enabled
            || profile.intel.enabled || profile.translation.enabled
        return config.config.general.eveLogDirectory == nil && readsLogs
    }
}
