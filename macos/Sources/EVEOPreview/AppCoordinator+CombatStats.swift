// SPDX-License-Identifier: GPL-3.0-or-later
//
// 协调器的战斗统计部分（缩略图上的 DPS 提示，docs/design-combat-stats.md 第 5 节），
// 对应 Windows 端的 coordinator/stats.rs：
// - combatSamplesArrived(_:)：跟踪服务读到的样本记进对应角色的滑动窗口。空闲转战斗时立即刷新，之后每秒刷新一次。
// - refreshCombatStats()：由各角色的快照得出每个缩略图的显示模型，与上次不同才交给缩略图管理器。
// - previewCombatStats()：「预览统计」，全部缩略图显示几秒示例数据，不要求功能已打开。
// 统计不经过规划器：数字每秒都在变，走规划会让整个布局跟着重算。没有战斗也没有预览时不跑定时任务，空闲没有开销。
// 游戏日志的启停在 AppCoordinator+CombatAlerts.swift，战斗提醒与战斗统计任何一个打开都会跟踪。

import Foundation
import EVEOPreviewCore
import EVEOPreviewPlatform

/// 战斗统计的会话状态，不持久化。
struct CombatStatsState {
    /// 每个角色的滑动窗口，键是日志里的收听者；空闲的在刷新时删掉。
    var trackers: [String: CombatStatsTracker] = [:]
    /// 预览到什么时刻为止。
    var previewUntil: Double?
    /// 每秒刷新一次的任务；nil 表示不需要刷新。
    var refreshTask: Task<Void, Never>?
    /// 最近一次交给缩略图的显示内容，没变时不再交。
    var applied: [WindowID: CombatStatsDisplay] = [:]
}

extension AppCoordinator {
    /// 有数据时两次刷新的间隔。
    private static let statsRefreshInterval: Duration = .seconds(1)
    /// 「预览统计」显示多久（秒）。
    private static let statsPreviewDuration = 6.0

    /// 武器名到图标的数据，由 SDE 生成；第一次要归类时才读。读不到时归类只靠关键词。
    private static let weapons: WeaponClassifier = {
        guard let url = BundleStaticDataProvider.bundledFile(named: "eve-weapons.json"),
              let data = try? Data(contentsOf: url) else { return WeaponClassifier() }
        return WeaponClassifier(json: data)
    }()

    /// 一批样本：按到达时刻记进各角色的滑动窗口。
    func combatSamplesArrived(_ batches: [CombatSampleBatch]) {
        let settings = profile.combatStats
        // 功能关着（例如只开了战斗提醒）时不记，迟到的样本也不生效。
        guard !isStopped, settings.enabled else { return }
        let current = now
        for batch in batches {
            combatStats.trackers[batch.character, default: CombatStatsTracker()]
                .record(batch.samples, now: current, window: settings.windowSeconds)
        }
        // 第一批样本立即显示；已经在按秒刷新时等下一次，数字不至于跳得看不清。
        if combatStats.refreshTask == nil {
            refreshCombatStats()
        }
    }

    /// 「预览统计」：全部缩略图显示示例数据，再按一次重新计时。
    func previewCombatStats() {
        combatStats.previewUntil = now + Self.statsPreviewDuration
        refreshCombatStats()
    }

    /// 重新得出每个缩略图的显示内容，变了才交给缩略图管理器，并开始或停止每秒的刷新。
    /// 在样本到达、到点与配置变化时调用。
    func refreshCombatStats() {
        guard !isStopped else { return }
        let current = now
        let settings = profile.combatStats
        // 预览期满后回到真实数据。
        if let until = combatStats.previewUntil, current >= until { combatStats.previewUntil = nil }
        if settings.enabled {
            combatStats.trackers = combatStats.trackers.compactMapValues { tracker in
                var tracker = tracker
                tracker.prune(now: current, window: settings.windowSeconds)
                return tracker.isIdle(now: current, window: settings.windowSeconds) ? nil : tracker
            }
        } else {
            combatStats.trackers = [:]
        }

        var next: [WindowID: CombatStatsDisplay] = [:]
        if combatStats.previewUntil != nil {
            // 预览按当前的开关与字号画，所见即所得；登录界面的客户端也显示。
            if let display = CombatStatsPresenter.display(CombatStatsPresenter.sampleSnapshot, settings: settings,
                                                          classify: Self.weapons.classify) {
                for client in registry.clients { next[client.id] = display }
            }
        } else {
            for (character, tracker) in combatStats.trackers {
                let snapshot = tracker.snapshot(now: current, window: settings.windowSeconds)
                guard let display = CombatStatsPresenter.display(snapshot, settings: settings,
                                                                 classify: Self.weapons.classify) else { continue }
                for client in clients(forCharacter: character) { next[client.id] = display }
            }
        }
        if next != combatStats.applied {
            combatStats.applied = next
            windowManager.applyCombatStats(next)
        }
        setCombatStatsTimer(running: combatStats.previewUntil != nil || !combatStats.trackers.isEmpty)
    }

    /// 停掉每秒的刷新。退出前调用。
    func stopCombatStats() {
        setCombatStatsTimer(running: false)
    }

    /// 开始或停止每秒的刷新；已是目标状态时不动。
    private func setCombatStatsTimer(running: Bool) {
        if running, combatStats.refreshTask == nil {
            combatStats.refreshTask = Task { [weak self] in
                while !Task.isCancelled {
                    try? await Task.sleep(for: AppCoordinator.statsRefreshInterval)
                    guard !Task.isCancelled else { return }
                    self?.refreshCombatStats()
                }
            }
        } else if !running {
            combatStats.refreshTask?.cancel()
            combatStats.refreshTask = nil
        }
    }
}
