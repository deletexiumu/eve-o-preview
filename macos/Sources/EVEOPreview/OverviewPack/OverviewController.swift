// SPDX-License-Identifier: GPL-3.0-or-later
//
// 自带总览的总控（docs/design-overview-pack.md 第 5 节）：一次只跑一个核对，期间又有新的请求时，
// 跑完再用最新的请求跑一次。「总览」页直接观察它的状态。什么时候核对由 AppCoordinator+Overview.swift 决定。

import Foundation
import Observation
import EVEOPreviewCore

/// 自带总览的总控。
@MainActor @Observable
final class OverviewController {
    /// 最近一次核对的结果；还没有结果时为 nil。
    private(set) var report: OverviewReport?
    /// 上次请求核对时的输入，配置变化时比较；nil 表示这次运行还没有核对过。
    @ObservationIgnored private(set) var requested: OverviewRequest?
    /// 有新结果时调用。
    @ObservationIgnored var onReport: ((OverviewRequest, OverviewReport) -> Void)?

    /// 核对与写入的实现。
    @ObservationIgnored private let installer: any OverviewInstalling
    /// 正在跑一次核对。
    @ObservationIgnored private var isRunning = false
    /// 跑完之后要用的下一个请求，只留最新的。
    @ObservationIgnored private var next: OverviewRequest?

    /// 用平台服务建总控，不读磁盘上的总览文件夹。
    init(installer: any OverviewInstalling) {
        self.installer = installer
    }

    /// 自带总览的清单。
    var manifest: OverviewManifest { installer.manifest }

    /// 核对一次。
    func check(_ request: OverviewRequest) {
        requested = request
        guard !isRunning else {
            next = request
            return
        }
        isRunning = true
        Task { [weak self, installer] in
            let result = await installer.sync(request)
            self?.finished(request, result)
        }
    }

    /// 一次核对完成：公布结果，有排着的请求时接着跑。
    private func finished(_ request: OverviewRequest, _ result: OverviewReport) {
        isRunning = false
        report = result
        onReport?(request, result)
        if let next {
            self.next = nil
            check(next)
        }
    }
}
