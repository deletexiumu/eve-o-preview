// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一次运行里的配置文件：启动时读入、保存、认出外部改动、迁移（docs/design-config-location.md 第 2～4 节）。
// 对应 Windows 版的 config_session。只在主线程上用；延迟写盘的计时与看文件的后台队列由应用管。
//
// 记着两样东西：
// - known：最近一次读到或写出的原文，与它不同才算外部改动；
// - persisted：那份原文对应的配置，内存里的配置与它不同才需要保存。
// 不能只比原文：手工编辑的排版与应用写出的不同，读入后会被立即写回；两台不同版本的应用共用一份配置时，
// 会互相写回，没完没了。
//
// 自选文件夹可能是同步盘或移动硬盘，那里的文件不新建、不改名：文件不在或读不懂时不写盘，等它恢复。

import Foundation

/// 写盘计数，主线程与看文件的后台队列共用。用锁保护，所以可以跨线程传。
public final class ConfigWriteCounter: @unchecked Sendable {
    private let lock = NSLock()
    /// 计数，读写都在锁内。
    private var count: UInt64 = 0

    /// 从 0 开始。
    public init() {}

    /// 现在的计数。
    public var value: UInt64 { lock.withLock { count } }

    /// 加一。
    func increment() { lock.withLock { count += 1 } }
}

/// 启动时读入的结果。
public struct OpenedConfig: Sendable {
    /// 会话。
    public var session: ConfigSession
    /// 可直接使用的配置。
    public var config: AppConfig
    /// 读取过程中的警告。
    public var warnings: [ConfigWarning]
}

/// 一次运行里的配置文件。
public struct ConfigSession: Sendable {
    /// 位置的规则；位置固定时为 nil，不能迁移。
    public let rules: ConfigLocationRules?
    /// 现在的位置。
    public private(set) var location: ConfigLocation
    /// 文件的状态。
    public private(set) var state: ConfigFileState = .ready
    /// 内存里的配置是不是从文件来的（或第一次运行的默认值）。
    /// 为假时用的是默认设置，不能写盘，免得默认值盖掉用户的文件。
    public private(set) var isLoaded = false
    /// 写盘计数，交给看文件的后台队列。迁移后换新的。
    public private(set) var writes = ConfigWriteCounter()

    /// 现在位置上的文件。
    private var store: JSONFileConfigStore
    /// 最近一次读到或写出的原文。
    private var known: Data?
    /// `known` 对应的配置；还没写过时为 nil。
    private var persisted: AppConfig?

    private init(location: ConfigLocation, rules: ConfigLocationRules?) {
        self.location = location
        self.rules = rules
        store = JSONFileConfigStore(fileURL: location.fileURL)
    }

    // MARK: - 启动

    /// 按规则确定位置并读入配置。
    public static func open(rules: ConfigLocationRules) -> OpenedConfig {
        open(ConfigSession(location: rules.resolve(), rules: rules))
    }

    /// 读一个固定的文件（环境变量或演示模式指定的），之后不能迁移。
    public static func open(fixed fileURL: URL) -> OpenedConfig {
        open(ConfigSession(location: .fixed(fileURL), rules: nil))
    }

    /// 读入；没读到时用默认配置。默认配置也要经过校验，与正常路径的形态一致。
    private static func open(_ session: ConfigSession) -> OpenedConfig {
        var session = session
        var warnings: [ConfigWarning] = []
        let config = session.location.kind == .custom ? session.openCustom() : session.openOwn(&warnings)
        let fallback = { ConfigValidator.normalized(AppConfig.makeDefault()).config }
        return OpenedConfig(session: session, config: config ?? fallback(), warnings: warnings)
    }

    /// 读默认文件夹里（或固定）的配置：不存在时用默认值，损坏时改名隔离（规则见 `JSONFileConfigStore.load`）。
    ///
    /// 认得出是本应用的、只是改错了几个字的文件不隔离：与运行中改坏一样说明哪里有错，改好后全部设置都回来。
    /// 应用自己写盘是原子的，不会留下半个文件，这种情形只可能是手工编辑造成的。
    private mutating func openOwn(_ warnings: inout [ConfigWarning]) -> AppConfig? {
        if let data = try? Data(contentsOf: store.fileURL), ConfigContent.isOurs(data),
           case .invalid(let detail) = ConfigContent(data) {
            state = .invalid(detail)
            return nil
        }
        do {
            let result = try store.load()
            warnings = result.warnings
            isLoaded = true
            // 新建的默认配置还没有文件，persisted 留空，第一次保存时就会写下来。
            known = try? Data(contentsOf: store.fileURL)
            persisted = known == nil ? nil : result.config
            return result.config
        } catch {
            if case .newerSchema(let found, let supported) = error {
                state = .newer(found: found, supported: supported)
            } else {
                state = .unreadable(error)
            }
            return nil
        }
    }

    /// 读自选文件夹里的配置：只读，不新建也不改名。
    private mutating func openCustom() -> AppConfig? {
        do {
            guard let data = try Self.read(store.fileURL) else {
                state = .missing
                return nil
            }
            return take(data)
        } catch {
            state = .unreadable(error)
            return nil
        }
    }

    // MARK: - 外部改动与保存

    /// 配置文件的完整路径。
    public var fileURL: URL { store.fileURL }

    /// 配置是否还没保存到文件里。
    public func isDirty(_ config: AppConfig) -> Bool { persisted != config }

    /// 后台队列送来的内容。是有效的外部改动时返回新配置，调用方应换上它。
    public mutating func external(_ data: Data, writes count: UInt64) -> AppConfig? {
        // 读到之后应用又写过盘：这份内容可能是应用自己写之前的，丢弃。
        guard count == writes.value else { return nil }
        if data == known {
            // 用户把改坏的文件改回了原样。启动时读失败的情形不会走到这里（那时 known 是空的）。
            state = .ready
            return nil
        }
        return take(data)
    }

    /// 保存。保存前核对一次文件，不覆盖别的程序刚写进去的改动。
    public mutating func save(_ config: AppConfig) -> ConfigSaveOutcome {
        guard isDirty(config) else { return .unchanged }
        var wasInvalid = false
        if case .invalid = state { wasInvalid = true }
        if let data = try? Data(contentsOf: store.fileURL) {
            if data == known {
                // 之前若是改坏的，现在已经改回来了。
                state = .ready
            } else if let external = take(data) {
                return .adopted(external)
            } else if !wasInvalid {
                // 刚刚才发现读不懂：可能正好赶上编辑器写到一半，先不动它。后台队列等文件稳定后会送来内容，
                // 调用方那时再保存一次；仍读不懂才当成改坏了处理。
                return .held
            }
        } else if location.kind == .custom, !Self.isFolder(location.folder) {
            // 自选的文件夹整个不见了（移动硬盘拔了）：等它回来，不在原来的路径上另建一个。
            state = .missing
        } else if isLoaded, state == .missing {
            // 文件夹刚回来、里面却没有文件：照常写一份新的。其余读不了的情形由写入报错。
            state = .ready
        }
        switch state {
        case .ready:
            return write(config, brokenCopy: nil)
        case .invalid where location.kind != .custom:
            // 改坏的文件：自己的文件夹里先存一份副本再写，自选文件夹里等用户改好（别的电脑可能也在用）。
            return overwriteInvalid(config)
        default:
            return .held
        }
    }

    /// 用当前配置覆盖读不懂的文件，原文件先复制为 `config.corrupt-<时间>.json`。
    /// 没有读到过配置时不做：内存里只是默认值，盖上去等于清空用户的设置。
    public mutating func overwriteInvalid(_ config: AppConfig) -> ConfigSaveOutcome {
        guard isLoaded, case .invalid = state else { return .held }
        let copy = store.quarantineURL(at: Date())
        do {
            try FileManager.default.copyItem(at: store.fileURL, to: copy)
        } catch {
            // 存不下副本就不覆盖，用户改到一半的内容还在原处。
            return .failed(.ioFailure(.quarantine, path: copy.path, reason: error.localizedDescription))
        }
        let outcome = write(config, brokenCopy: copy)
        // 没写成时原文件还在原处，副本没有用；不删的话每次重试都会多出一份。
        if case .failed = outcome { try? ConfigLocationRules.removeIfExists(copy) }
        return outcome
    }

    /// 写盘并记下写了什么。
    private mutating func write(_ config: AppConfig, brokenCopy: URL?) -> ConfigSaveOutcome {
        // 写之前与之后各加一次：后台队列在这期间读到的都作废，写完后它会再看到一次变化。
        writes.increment()
        defer { writes.increment() }
        do {
            let data = try JSONFileConfigStore.encode(config)
            try store.write(data)
            remember(data, config)
            return .saved(brokenCopy: brokenCopy)
        } catch {
            return .failed(error)
        }
    }

    /// 收下文件的内容：有效时记住并返回配置，无效时只改状态。
    private mutating func take(_ data: Data) -> AppConfig? {
        switch ConfigContent(data) {
        case .valid(let config):
            remember(data, config)
            return config
        case .invalid(let detail):
            state = .invalid(detail)
            return nil
        case .newer(let found, let supported):
            state = .newer(found: found, supported: supported)
            return nil
        }
    }

    /// 文件与内存一致了：记下原文与配置，恢复正常。
    private mutating func remember(_ data: Data, _ config: AppConfig) {
        known = data
        persisted = config
        isLoaded = true
        state = .ready
    }

    // MARK: - 迁移

    /// 把配置迁移到 `target`。调用方要先保存等待中的改动。失败时撤销已做的，仍用原来的位置。
    public mutating func move(to target: ConfigLocation, resolution: ConfigMoveResolution,
                              config: AppConfig) throws(ConfigMoveError) -> ConfigMoveOutcome {
        guard let rules, !target.isSameFolder(as: location) else { return .alreadyThere }
        let targetStore = JSONFileConfigStore(fileURL: target.fileURL)
        let existing: Data?
        do {
            existing = try Self.read(target.fileURL)
        } catch {
            throw .file(error)
        }
        if let existing {
            switch try settle(target.kind, resolution, existing) {
            case .ask:
                return .conflict
            case .use(let found):
                // 使用已有的：只换位置，那份文件一个字节都不动。
                try Self.commit(target, rules)
                relocate(to: target, targetStore, existing, found)
                return .switched(found)
            case .overwrite:
                break
            }
        }
        do {
            let data = try Self.writeTarget(targetStore, existing: existing, config: config)
            try Self.commit(target, rules)
            relocate(to: target, targetStore, data, config)
        } catch {
            Self.restore(target.fileURL, existing)
            throw error
        }
        return .moved
    }

    /// 目标里已有配置时的处理。
    private enum Choice {
        /// 问用户。
        case ask
        /// 使用它。
        case use(AppConfig)
        /// 覆盖它。
        case overwrite
    }

    /// 目标文件夹里已有 config.json 时怎么办。
    private func settle(_ kind: ConfigLocation.Kind, _ resolution: ConfigMoveResolution,
                        _ data: Data) throws(ConfigMoveError) -> Choice {
        // 回默认位置不用问：那里的是迁出时留下的旧副本，覆盖它（先存一份）。
        // 但现在没有读到配置时，内存里只是默认值，那份旧副本反而是用户的设置，拿来用。
        // 同样的道理，没读到配置时也不覆盖别处有效的设置，界面上这时没有「覆盖」这一项。
        let decided: ConfigMoveResolution
        switch (kind, isLoaded) {
        case (.standard, true): decided = .overwrite
        case (.standard, false): decided = .useExisting
        case (_, false) where resolution == .overwrite: decided = .ask
        default: decided = resolution
        }
        // 不是本应用的文件：无论怎么选都不能用、不能动。默认文件夹是本应用自己的，那里的不用怀疑。
        guard kind == .standard || ConfigContent.isOurs(data) else { throw .foreign }
        let content = ConfigContent(data)
        // 版本太新的既读不了，也不能用旧版本的内容盖掉。
        if case .newer(let found, let supported) = content { throw .newer(found: found, supported: supported) }
        switch (decided, content) {
        case (.ask, _): return .ask
        case (.useExisting, .valid(let config)): return .use(config)
        case (.useExisting, .invalid(let detail)): throw .invalid(detail)
        default: return .overwrite
        }
    }

    /// 写目标文件：已有的先存副本，再写入，最后读回核对。返回写入的原文。
    private static func writeTarget(_ store: JSONFileConfigStore, existing: Data?,
                                    config: AppConfig) throws(ConfigMoveError) -> Data {
        if existing != nil {
            let copy = store.replacedURL(at: Date())
            do {
                try FileManager.default.copyItem(at: store.fileURL, to: copy)
            } catch {
                throw .file(.ioFailure(.backup, path: copy.path, reason: error.localizedDescription))
            }
        }
        // 块里有 throw 语句，编译器不推断错误类型，要写明。
        do throws(ConfigError) {
            let data = try JSONFileConfigStore.encode(config)
            try store.write(data)
            // 读回核对：有的网络盘写入「成功」却读不到，这时不能切换过去。
            guard try read(store.fileURL) == data else {
                let reason = CocoaError(.fileReadCorruptFile).localizedDescription
                throw ConfigError.ioFailure(.read, path: store.fileURL.path, reason: reason)
            }
            return data
        } catch {
            throw .file(error)
        }
    }

    /// 记下新位置。
    private static func commit(_ target: ConfigLocation, _ rules: ConfigLocationRules) throws(ConfigMoveError) {
        do {
            try rules.commit(target)
        } catch {
            throw .file(.ioFailure(.write, path: target.folder.path, reason: error.localizedDescription))
        }
    }

    /// 换到新位置。写盘计数换新的，旧位置的后台队列送来的内容不会混进来（调用方应重建看文件的对象）。
    private mutating func relocate(to target: ConfigLocation, _ store: JSONFileConfigStore, _ data: Data,
                                   _ config: AppConfig) {
        location = target
        self.store = store
        writes = ConfigWriteCounter()
        remember(data, config)
    }

    // MARK: - 文件

    /// 读文件；不存在时返回 nil，其余失败抛 `.ioFailure`。
    private static func read(_ url: URL) throws(ConfigError) -> Data? {
        do {
            return try Data(contentsOf: url)
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
            return nil
        } catch {
            throw .ioFailure(.read, path: url.path, reason: error.localizedDescription)
        }
    }

    /// 迁移失败后把目标文件恢复原样：原来有就写回去，原来没有就删掉。恢复不了时没有别的办法，副本还在旁边。
    private static func restore(_ url: URL, _ existing: Data?) {
        if let existing {
            try? existing.write(to: url, options: [.atomic])
        } else {
            try? ConfigLocationRules.removeIfExists(url)
        }
    }

    /// 是不是一个存在的文件夹。
    private static func isFolder(_ url: URL) -> Bool {
        var isDirectory: ObjCBool = false
        return FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory) && isDirectory.boolValue
    }
}
