// SPDX-License-Identifier: GPL-3.0-or-later
//
// 演示模式的假总览安装：清单用真的（页面照常显示名字与标签），不碰磁盘上的总览文件夹。
// 环境变量 `EVEO_FAKE_OVERVIEW` 可以指定状态（`modified`、`noAccess` 等），用来查看各种说明。

import Foundation
import EVEOPreviewCore
import EVEOPreviewPlatform

/// 假的总览安装。
struct FakeOverviewInstaller: OverviewInstalling {
    let manifest = OverviewInstaller().manifest

    /// 按开关返回「已是最新」或「还没放入」，不读写文件。
    func sync(_ request: OverviewRequest) async -> OverviewReport {
        let forced = ProcessInfo.processInfo.environment["EVEO_FAKE_OVERVIEW"].flatMap(OverviewStatus.init)
        return OverviewReport(status: forced ?? (request.enabled ? .current : .missing),
                              name: manifest.packs.first?.name ?? "")
    }
}
