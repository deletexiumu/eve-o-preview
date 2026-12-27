// SPDX-License-Identifier: GPL-3.0-or-later
//
// 自带总览的规则（docs/design-overview-pack.md 第 4 节），对应 Windows 的 eveo-core/src/overview.rs。只做纯计算：
// - OverviewManifest：总览的名字、版本与发布过的每一版的散列；
// - OverviewRules：总览文件夹的位置、该不该写与怎么写、几份总览合起来显示哪一个状态。
// 读写文件在平台层的 OverviewInstaller。用例在 shared/fixtures/overview，两端共用。

import Foundation

/// 自带总览的清单（shared/static/overview/manifest.json）。
public struct OverviewManifest: Sendable, Equatable, Decodable {
    /// 一份总览。
    public struct Pack: Sendable, Equatable, Decodable {
        /// 名字，也是写进总览文件夹的文件名（不含扩展名）。
        public var name: String
        /// 成品在仓库与应用包里的文件名。
        public var file: String
        /// 发布过的每一版的 SHA-256，最后一项是当前版。
        public var released: [String]

        /// 写进总览文件夹的文件名。
        public var fileName: String { name + ".yaml" }
    }

    /// 版本，写成日期。
    public var version: String
    /// 标签名，从左到右。
    public var tabs: [String]
    /// 每一份总览。
    public var packs: [Pack]

    /// 用各字段建清单，默认是一份都没有（应用包里缺文件时用它）。
    public init(version: String = "", tabs: [String] = [], packs: [Pack] = []) {
        self.version = version
        self.tabs = tabs
        self.packs = packs
    }
}

/// `EVE` 文件夹的情况。
public enum OverviewFolderAccess: String, Sendable, Decodable {
    /// 在，也能读。
    case found
    /// 不在。
    case missing
    /// 没有「文稿」的权限。
    case denied
}

/// 一份总览的状态。`allCases` 从好到坏排列，`OverviewRules.worst` 靠这个顺序。
public enum OverviewStatus: String, Sendable, Decodable, CaseIterable {
    /// 总览文件夹里就是当前版。
    case current
    /// 没有文件。
    case missing
    /// 是以前发布过的一版。
    case outdated
    /// 同名文件是用户自己的。
    case modified
    /// 读写失败。
    case failed
    /// 没有权限。
    case noAccess
    /// 没有 `EVE` 文件夹。
    case noEVEFolder

    /// 坏的程度，越大越要用户留意。
    var severity: Int { Self.allCases.firstIndex(of: self) ?? 0 }
}

/// 要做的写入。
public enum OverviewWrite: String, Sendable, Decodable {
    /// 不写。
    case none
    /// 只在文件不存在时创建。
    case create
    /// 替换以前发布过的一版。
    case replace
}

/// 自带总览的规则。
public enum OverviewRules {
    /// 判断一份总览的状态与要做的写入（4.2 节）。`file` 是目标文件的 SHA-256，没有文件时为 nil。
    public static func plan(folder: OverviewFolderAccess, file: String?, enabled: Bool,
                            released: [String]) -> (status: OverviewStatus, write: OverviewWrite) {
        switch folder {
        case .missing: return (.noEVEFolder, .none)
        case .denied: return (.noAccess, .none)
        case .found: break
        }
        // 开关关着时只报告状态，不写。
        guard let file else { return (.missing, enabled ? .create : .none) }
        if file == released.last { return (.current, .none) }
        if released.contains(file) { return (.outdated, enabled ? .replace : .none) }
        // 不是我们发布过的任何一版：用户自己的文件，不碰。
        return (.modified, .none)
    }

    /// 几份总览里最需要用户留意的一份的下标；一样坏时取前面的。没有总览时返回 nil。
    public static func worst(_ statuses: [OverviewStatus]) -> Int? {
        guard let highest = statuses.map(\.severity).max() else { return nil }
        return statuses.firstIndex { $0.severity == highest }
    }

    /// `EVE` 文件夹的位置（4.1 节）。`configured` 是配置里的日志目录（开头的 `~` 已展开），`documents` 是「文稿」文件夹。
    ///
    /// 填成 `Chatlogs` 或 `Gamelogs` 时先取上一级。只有日志目录的最后两段是 `EVE/logs` 时才用它的上一级：
    /// 日志的备份可能放在别处，游戏不会去那里找总览。
    public static func eveDirectory(configured: String?, documents: String) -> String {
        let automatic = CombatLogDirectory.trimmedTrailingSlashes(documents) + "/EVE"
        let trimmed = configured?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !trimmed.isEmpty else { return automatic }
        var parts = trimmed.split(separator: "/").map(String.init)
        if let last = parts.last?.lowercased(), last == "chatlogs" || last == "gamelogs" { parts.removeLast() }
        guard trimmed.hasPrefix("/"), parts.count >= 2, parts.removeLast().lowercased() == "logs",
              parts.last?.lowercased() == "eve" else { return automatic }
        return "/" + parts.joined(separator: "/")
    }

    /// 总览文件夹的位置。
    public static func overviewDirectory(configured: String?, documents: String) -> String {
        eveDirectory(configured: configured, documents: documents) + "/" + overviewFolderName
    }

    /// 总览文件夹的名字，在 `EVE` 文件夹下。
    public static let overviewFolderName = "Overview"
}
