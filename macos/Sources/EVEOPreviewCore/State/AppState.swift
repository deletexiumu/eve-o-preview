// SPDX-License-Identifier: GPL-3.0-or-later
//
// 应用自己记下的状态（v1.1 设计 3.3 节），存在 `state.json`，与用户的 `config.json` 分开：
// - `config.json` 每次改动都重建热键规划并重算，每天写一次检查时刻不应触发这些事。
// - `config.json` 读取失败时整个会话不写盘，那种情况下「跳过此版本」仍应记得住。
// - `state.json` 丢了只是多检查一次更新。
//
// 全部字段用 decodeIfPresent：缺键取默认值。嵌套的记录（发布信息、待装的更新等）结构不符时整个解码失败，
// 由 `JSONStateStore.load()` 退回默认状态。

import Foundation

/// `state.json` 的顶层结构。
public struct AppState: Sendable, Equatable, Codable {
    /// 状态文件的版本，当前是 1。不是 1 时 `load()` 返回默认状态。
    public var stateVersion: Int
    /// 更新功能的记录。
    public var updates: UpdateState
    /// 诊断功能的记录。
    public var diagnostics: DiagnosticsState
    /// 已经补到配置里的一次性默认值（`OneTimeDefaults` 的 id），v1.2 新增，缺键时为空。
    public var appliedDefaults: [String]
    /// 预警与翻译的记录（docs/macos/design-intel-translate.md 3.1 节），缺键时为空。
    public var chat: ChatState
    /// 成功读过的 `EVE` 文件夹，说明有它所在位置的权限，启动时可以直接核对自带的总览（docs/design-overview-pack.md D6）。
    /// 1.13.0 新增，缺键时为 nil。
    public var overviewDirectoryUsed: String?

    /// 当前的状态文件版本。
    public static let currentVersion = 1

    /// 用各字段建状态；全部取默认值时就是默认状态。
    public init(stateVersion: Int = AppState.currentVersion, updates: UpdateState = UpdateState(),
                diagnostics: DiagnosticsState = DiagnosticsState(), appliedDefaults: [String] = [],
                chat: ChatState = ChatState(), overviewDirectoryUsed: String? = nil) {
        self.stateVersion = stateVersion
        self.updates = updates
        self.diagnostics = diagnostics
        self.appliedDefaults = appliedDefaults
        self.chat = chat
        self.overviewDirectoryUsed = overviewDirectoryUsed
    }

    /// 缺键取默认值。
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        stateVersion = try c.decodeIfPresent(Int.self, forKey: .stateVersion) ?? AppState.currentVersion
        updates = try c.decodeIfPresent(UpdateState.self, forKey: .updates) ?? UpdateState()
        diagnostics = try c.decodeIfPresent(DiagnosticsState.self, forKey: .diagnostics) ?? DiagnosticsState()
        appliedDefaults = try c.decodeIfPresent([String].self, forKey: .appliedDefaults) ?? []
        // 预警的记录解不出来时单独丢掉，不连累更新与诊断的记录（做法同 intermediateNotes）。
        chat = (try? c.decodeIfPresent(ChatState.self, forKey: .chat)) ?? ChatState()
        overviewDirectoryUsed = try c.decodeIfPresent(String.self, forKey: .overviewDirectoryUsed)
    }
}

/// 预警与翻译的记录（docs/macos/design-intel-translate.md 3.1 节、6.2 节）。
public struct ChatState: Sendable, Equatable, Codable {
    /// 手动设置的位置，角色名 → 位置。角色登录后一直停在同一个星系时没有自动线索，靠它在重启后恢复。
    public var manualLocations: [String: CharacterLocation]

    /// 用手动位置建记录，默认为空。
    public init(manualLocations: [String: CharacterLocation] = [:]) {
        self.manualLocations = manualLocations
    }

    /// 缺键取默认值；位置表结构不符时取空表。
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        manualLocations = (try? c.decodeIfPresent([String: CharacterLocation].self, forKey: .manualLocations)) ?? [:]
    }
}

/// 更新功能的记录（8.4、8.5、9.3 节）。
public struct UpdateState: Sendable, Equatable, Codable {
    /// 最近一次得到服务器答复的时刻。
    public var lastCheckAt: Date?
    /// 上次检查得到的发布信息：重启后据此恢复提示，不必先发请求。
    /// （1.4.x 及更早版本还存了 GitHub 答复的 `etag`，1.5.0 起读清单、不用 ETag，旧键读时忽略、写时不再写出。）
    public var cachedRelease: ReleaseInfo?
    /// 被限流时可以再试的时刻。1.5.0 起清单不经 GitHub 的接口、不会被限流，启动时清掉 1.4.x 留下的值。
    public var rateLimitedUntil: Date?
    /// 用户选了「跳过此版本」的版本号。
    public var skippedVersion: String?
    /// 已下载并核对过、等待安装的更新。
    public var prepared: PreparedUpdate?
    /// 最近一次安装的结果。
    public var lastInstall: InstallRecord?
    /// 上次安装换下来的旧包所在的目录，下次启动时删除。
    public var staleStagingPath: String?
    /// `cachedRelease` 与正在运行的版本之间各版本的说明（8.8 节），1.1.4 新增，缺键时为 nil。
    public var intermediateNotes: IntermediateReleaseNotes?
    /// 接受过的更新清单的最大序号（docs/update-manifest.md 第 4 节第 2 条），1.5.0 新增，缺键时为 nil。
    /// 只在正式地址下读写；拿到序号更小的清单时按那个源失败处理，防止旧清单被重放。
    public var manifestSequence: UInt64?

    /// 用各字段建记录，默认全部为空。
    public init(lastCheckAt: Date? = nil, cachedRelease: ReleaseInfo? = nil,
                rateLimitedUntil: Date? = nil, skippedVersion: String? = nil, prepared: PreparedUpdate? = nil,
                lastInstall: InstallRecord? = nil, staleStagingPath: String? = nil,
                intermediateNotes: IntermediateReleaseNotes? = nil, manifestSequence: UInt64? = nil) {
        self.lastCheckAt = lastCheckAt
        self.cachedRelease = cachedRelease
        self.rateLimitedUntil = rateLimitedUntil
        self.skippedVersion = skippedVersion
        self.prepared = prepared
        self.lastInstall = lastInstall
        self.staleStagingPath = staleStagingPath
        self.intermediateNotes = intermediateNotes
        self.manifestSequence = manifestSequence
    }

    /// 缺键取 nil。其余字段结构不符时照旧整个解码失败（由 `load()` 退回默认状态）；只有 `intermediateNotes`
    /// 解不出来时单独丢掉：它只是显示用的缓存，不应连累「跳过此版本」、待装的更新等记录。
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        lastCheckAt = try c.decodeIfPresent(Date.self, forKey: .lastCheckAt)
        cachedRelease = try c.decodeIfPresent(ReleaseInfo.self, forKey: .cachedRelease)
        rateLimitedUntil = try c.decodeIfPresent(Date.self, forKey: .rateLimitedUntil)
        skippedVersion = try c.decodeIfPresent(String.self, forKey: .skippedVersion)
        prepared = try c.decodeIfPresent(PreparedUpdate.self, forKey: .prepared)
        lastInstall = try c.decodeIfPresent(InstallRecord.self, forKey: .lastInstall)
        staleStagingPath = try c.decodeIfPresent(String.self, forKey: .staleStagingPath)
        intermediateNotes = try? c.decodeIfPresent(IntermediateReleaseNotes.self, forKey: .intermediateNotes)
        manifestSequence = try c.decodeIfPresent(UInt64.self, forKey: .manifestSequence)
    }
}

/// 一次安装的结果。
public struct InstallRecord: Sendable, Equatable, Codable {
    /// 要装的版本。
    public var version: String
    /// 安装前的版本。
    public var fromVersion: String
    /// 安装的时刻。
    public var at: Date
    /// 是否成功。
    public var succeeded: Bool
    /// 失败时 `UpdateError` 的名称，如 `checksumMismatch`。
    public var errorCode: String?

    /// 用各字段建记录。
    public init(version: String, fromVersion: String, at: Date, succeeded: Bool, errorCode: String? = nil) {
        self.version = version
        self.fromVersion = fromVersion
        self.at = at
        self.succeeded = succeeded
        self.errorCode = errorCode
    }
}

/// 诊断功能的记录（6.3 节）。
public struct DiagnosticsState: Sendable, Equatable, Codable {
    /// 检测到、用户还没有处理的崩溃。
    public var pendingCrash: PendingCrash?
    /// 用户选了「不报告」的会话编号，最多保留 20 个。
    public var dismissedSessionIDs: [String]

    /// `dismissedSessionIDs` 最多保留的个数。
    public static let maxDismissedSessions = 20

    /// 用各字段建记录，默认全部为空。
    public init(pendingCrash: PendingCrash? = nil, dismissedSessionIDs: [String] = []) {
        self.pendingCrash = pendingCrash
        self.dismissedSessionIDs = dismissedSessionIDs
    }

    /// 缺键取默认值。
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        pendingCrash = try c.decodeIfPresent(PendingCrash.self, forKey: .pendingCrash)
        dismissedSessionIDs = try c.decodeIfPresent([String].self, forKey: .dismissedSessionIDs) ?? []
    }
}

/// 检测到的一次崩溃。
public struct PendingCrash: Sendable, Equatable, Codable {
    /// 崩溃的那次运行的会话编号。
    public var sessionID: String
    /// 那次运行的应用版本。
    public var appVersion: String
    /// 那次运行开始的时刻。
    public var startedAt: Date
    /// 检测到崩溃的时刻。
    public var detectedAt: Date
    /// 匹配到的崩溃报告的文件名，最新的在前。
    public var reportFileNames: [String]

    /// 用各字段建记录。
    public init(sessionID: String, appVersion: String, startedAt: Date, detectedAt: Date, reportFileNames: [String]) {
        self.sessionID = sessionID
        self.appVersion = appVersion
        self.startedAt = startedAt
        self.detectedAt = detectedAt
        self.reportFileNames = reportFileNames
    }
}
