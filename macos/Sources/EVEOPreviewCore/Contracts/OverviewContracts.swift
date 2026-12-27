// SPDX-License-Identifier: GPL-3.0-or-later
//
// 自带总览的平台协议（docs/design-overview-pack.md）：把总览放进 EVE 的总览文件夹。
// 实现在平台层的 OverviewInstaller，演示模式用 FakeOverviewInstaller。

import Foundation

/// 一次核对要的东西。
public struct OverviewRequest: Sendable, Equatable {
    /// `EVE` 文件夹。
    public var eveDirectory: String
    /// 是否自动放入。
    public var enabled: Bool

    /// 用文件夹与开关建一个请求。
    public init(eveDirectory: String, enabled: Bool) {
        self.eveDirectory = eveDirectory
        self.enabled = enabled
    }
}

/// 一次核对的结果。
public struct OverviewReport: Sendable, Equatable {
    /// 几份合起来的状态。
    public var status: OverviewStatus
    /// 这个状态是哪一份的，是总览的名字。
    public var name: String

    /// 用状态与名字建一个结果。
    public init(status: OverviewStatus, name: String) {
        self.status = status
        self.name = name
    }

    /// 这次有没有真的读到总览文件夹，说明已经有「文稿」的权限。
    public var reachedFolder: Bool {
        switch status {
        case .current, .missing, .outdated, .modified: return true
        case .failed, .noAccess, .noEVEFolder: return false
        }
    }
}

/// 自带总览的核对与写入。
public protocol OverviewInstalling: Sendable {
    /// 自带总览的清单；应用包里缺文件时是空的。
    var manifest: OverviewManifest { get }
    /// 核对每一份总览，需要时写入。第一次读「文稿」时系统会弹权限提示，用户回答之前不返回。
    func sync(_ request: OverviewRequest) async -> OverviewReport
}
