// SPDX-License-Identifier: GPL-3.0-or-later
//
// ConfigSession、ConfigLocationRules 与 ConfigFileWatcher 的用例：在临时目录里走真实的文件。
// 目录下有 standard（默认）与 custom（自选）两个文件夹。与 Windows 版 config_session_tests 用同样的情形。

import Foundation
import Testing
@testable import EVEOPreviewCore

/// 一个用例的临时目录，用例结束时随对象释放而删除。
private final class Sandbox {
    /// 根目录。
    let root: URL

    init() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("eveo-session-\(UUID().uuidString)", isDirectory: true)
        for name in ["standard", "custom"] {
            try FileManager.default.createDirectory(at: folder(name), withIntermediateDirectories: true)
        }
    }

    deinit { try? FileManager.default.removeItem(at: root) }

    /// 子文件夹。
    func folder(_ name: String) -> URL { root.appendingPathComponent(name, isDirectory: true) }

    /// 某个文件夹里的配置文件。
    func file(_ name: String) -> URL { folder(name).appendingPathComponent("config.json") }

    /// 位置的规则。
    var rules: ConfigLocationRules { ConfigLocationRules(defaultFolder: folder("standard")) }

    /// 自选文件夹这个位置。
    var custom: ConfigLocation { rules.classify(folder("custom")) }

    /// 像启动时那样打开。
    func open() -> OpenedConfig { ConfigSession.open(rules: rules) }

    /// 在默认位置写好一份配置再打开。
    func opened(_ config: AppConfig) throws -> ConfigSession {
        try JSONFileConfigStore.encode(config).write(to: file("standard"))
        return open().session
    }

    /// 读出某个文件夹里的配置。
    func stored(_ name: String) throws -> AppConfig {
        try ConfigMigrator.decode(Data(contentsOf: file(name))).config
    }

    /// 某个文件夹里名字含 `part` 的文件有几个。
    func count(_ name: String, _ part: String) throws -> Int {
        try FileManager.default.contentsOfDirectory(atPath: folder(name).path).filter { $0.contains(part) }.count
    }
}

/// 一份能认出来的配置：默认配置加上指定的不透明度。
private func sample(_ opacity: Double) -> AppConfig {
    var config = ConfigValidator.normalized(AppConfig.makeDefault()).config
    config.profiles[0].thumbnail.opacity = opacity
    // 方案的 ID 是随机的，固定下来，几份样本之间只差不透明度。
    let id = "00000000-0000-4000-8000-000000000001"
    config.profiles[0].id = id
    config.activeProfileID = id
    return config
}

/// 编码成文件内容。
private func encoded(_ config: AppConfig) throws -> Data { try JSONFileConfigStore.encode(config) }

/// 去掉第一个逗号，改成一份语法有错的内容。
private func broken(_ config: AppConfig) throws -> Data {
    var text = String(decoding: try encoded(config), as: UTF8.self)
    text.remove(at: try #require(text.firstIndex(of: ",")))
    return Data(text.utf8)
}

/// 位置、保存、外部改动与迁移。
struct ConfigSessionTests {
    /// 第一次运行：默认配置算作还没保存，保存一次后不再重复写。
    @Test func firstRunSavesDefaultOnce() throws {
        let box = try Sandbox()
        var opened = box.open()
        #expect(opened.warnings == [.createdDefault])
        #expect(opened.session.save(opened.config) == .saved(brokenCopy: nil))
        #expect(opened.session.save(opened.config) == .unchanged)
        #expect(try box.stored("standard") == opened.config)
    }

    /// 迁移到自选文件夹：立即生效，重启后从那里读；恢复默认时覆盖旧副本并先存一份，不用问。
    @Test func customFolderAndBackToDefault() throws {
        let box = try Sandbox()
        let config = sample(0.5)
        var session = try box.opened(config)
        #expect(try session.move(to: box.custom, resolution: .ask, config: config) == .moved)
        #expect(box.open().session.location == box.custom)
        // 原来的文件留着。
        #expect(try box.stored("standard") == config)
        let changed = sample(0.6)
        #expect(session.save(changed) == .saved(brokenCopy: nil))
        #expect(try box.stored("standard") == config)
        // 再选同一个文件夹（写法不同）什么也不做。
        let same = box.rules.classify(box.folder("custom/../custom"))
        #expect(try session.move(to: same, resolution: .ask, config: changed) == .alreadyThere)
        #expect(try session.move(to: box.rules.standardLocation, resolution: .ask, config: changed) == .moved)
        #expect(box.open().config == changed)
        #expect(box.open().session.location.kind == .standard)
        #expect(try box.count("standard", "replaced") == 1)
        #expect(try box.stored("custom") == changed)
    }

    /// 目标里已有本应用的配置：先问；使用时一个字节都不动，覆盖时先存副本。
    @Test func existingConfigNeedsAChoice() throws {
        let box = try Sandbox()
        let (mine, theirs) = (sample(0.5), sample(0.9))
        var session = try box.opened(mine)
        try encoded(theirs).write(to: box.file("custom"))
        #expect(try session.move(to: box.custom, resolution: .ask, config: mine) == .conflict)
        #expect(session.location.kind == .standard)
        var overwriting = session
        #expect(try session.move(to: box.custom, resolution: .useExisting, config: mine) == .switched(theirs))
        #expect(!session.isDirty(theirs))
        #expect(try overwriting.move(to: box.custom, resolution: .overwrite, config: mine) == .moved)
        #expect(try box.stored("custom") == mine)
        #expect(try box.count("custom", "replaced") == 1)
    }

    /// 别的软件的 config.json 与版本太新的配置：怎么选都报错，文件与位置都不变。
    @Test(arguments: [#"{"theme": 1}"#, "not json", #"{"schemaVersion": 99, "profiles": []}"#])
    func foreignOrNewerTargetIsRefused(text: String) throws {
        let box = try Sandbox()
        let config = sample(0.5)
        var session = try box.opened(config)
        try Data(text.utf8).write(to: box.file("custom"))
        let expected: ConfigMoveError = text.contains("99")
            ? .newer(found: 99, supported: ConfigMigrator.currentSchemaVersion) : .foreign
        for resolution in ConfigMoveResolution.allCases {
            #expect(throws: expected) {
                try session.move(to: box.custom, resolution: resolution, config: config)
            }
        }
        #expect(try String(contentsOf: box.file("custom"), encoding: .utf8) == text)
        #expect(box.open().session.location.kind == .standard)
    }

    /// 记录新位置失败（location.json 的位置被一个文件夹占了）：目标文件恢复原样，仍用原来的位置。
    @Test func failedMoveIsUndone() throws {
        let box = try Sandbox()
        let config = sample(0.5)
        var session = try box.opened(config)
        let blocker = box.folder("standard/location.json/inside")
        try FileManager.default.createDirectory(at: blocker, withIntermediateDirectories: true)
        #expect(throws: ConfigMoveError.self) {
            try session.move(to: box.custom, resolution: .ask, config: config)
        }
        #expect(try box.count("custom", "config") == 0)
        #expect(session.location.kind == .standard)
    }

    /// 手工改了文件（带 BOM、压成一行）：读入新配置，且不写回。
    @Test func externalEditIsAdoptedWithoutWriteBack() throws {
        let box = try Sandbox()
        var session = try box.opened(sample(0.5))
        let edited = sample(0.8)
        let bytes = try Data([0xEF, 0xBB, 0xBF]) + JSONEncoder().encode(edited)
        try bytes.write(to: box.file("standard"))
        let writes = session.writes.value
        #expect(session.external(bytes, writes: writes) == edited)
        #expect(session.save(edited) == .unchanged)
        #expect(try Data(contentsOf: box.file("standard")) == bytes)
        // 同一份内容再送来一次不算改动。
        #expect(session.external(bytes, writes: writes) == nil)
        // 重启后仍读得出来。
        #expect(box.open().config == edited)
    }

    /// 后台读到旧内容之后应用又写了盘：那份旧内容不能把刚保存的改动冲掉。
    @Test func staleContentIsDropped() throws {
        let box = try Sandbox()
        let (old, new) = (sample(0.5), sample(0.6))
        var session = try box.opened(old)
        let writes = session.writes.value
        #expect(session.save(new) == .saved(brokenCopy: nil))
        #expect(session.external(try encoded(old), writes: writes) == nil)
        #expect(try box.stored("standard") == new)
    }

    /// 保存前发现文件刚被别的程序改过：以外部改动为准。
    @Test func saveYieldsToExternalEdit() throws {
        let box = try Sandbox()
        var session = try box.opened(sample(0.5))
        let external = sample(0.9)
        try encoded(external).write(to: box.file("standard"))
        #expect(session.save(sample(0.6)) == .adopted(external))
        #expect(try box.stored("standard") == external)
    }

    /// 改坏了文件：说明带行号，继续用原来的设置；改回原样后恢复；这时应用内有改动，先存副本再写。
    @Test func brokenEditIsReportedAndKeptAside() throws {
        let box = try Sandbox()
        let config = sample(0.5)
        var session = try box.opened(config)
        let text = try broken(config)
        try text.write(to: box.file("standard"))
        #expect(session.external(text, writes: 0) == nil)
        guard case .invalid(let detail) = session.state else {
            Issue.record("应当是读不懂：\(session.state)")
            return
        }
        #expect(detail.contains("line"))
        #expect(session.external(try encoded(config), writes: 0) == nil)
        #expect(session.state == .ready)
        // 保存时才发现文件是坏的：可能还没写完，第一次先等等；仍是坏的才存副本再写。
        #expect(session.save(sample(0.6)) == .held)
        #expect(try Data(contentsOf: box.file("standard")) == text)
        guard case .saved(let copy?) = session.save(sample(0.6)) else {
            Issue.record("应当先存副本再写")
            return
        }
        #expect(try Data(contentsOf: copy) == text)
        #expect(session.state == .ready)
    }

    /// 结构不符时说出是哪个字段。
    @Test func wrongTypeNamesTheField() throws {
        guard case .invalid(let detail) = ConfigContent(Data(#"{"schemaVersion": 1, "profiles": 5}"#.utf8)) else {
            Issue.record("应当是读不懂")
            return
        }
        #expect(detail.contains("profiles"))
    }

    /// 启动时发现文件改错了几个字：不隔离也不覆盖，改好后全部设置都回来。
    @Test func typoFoundAtStartupIsNotQuarantined() throws {
        let box = try Sandbox()
        let config = sample(0.5)
        let text = try broken(config)
        try text.write(to: box.file("standard"))
        var session = box.open().session
        #expect(!session.isLoaded)
        #expect(session.save(sample(0.6)) == .held)
        // 内存里只是默认值，用户要求覆盖也不做，也不能拿它盖掉别处有效的配置。
        #expect(session.overwriteInvalid(sample(0.6)) == .held)
        try encoded(config).write(to: box.file("custom"))
        #expect(try session.move(to: box.custom, resolution: .overwrite, config: sample(0.6)) == .conflict)
        #expect(try Data(contentsOf: box.file("standard")) == text)
        #expect(session.external(try encoded(config), writes: 0) == config)
        #expect(session.isLoaded)
    }

    /// 自选文件夹里的文件改坏了：不写、不改名，点了「用当前设置覆盖」才写。
    @Test func brokenCustomFileIsLeftAlone() throws {
        let box = try Sandbox()
        let config = sample(0.5)
        var session = try box.opened(config)
        _ = try session.move(to: box.custom, resolution: .ask, config: config)
        try Data("{ broken".utf8).write(to: box.file("custom"))
        let changed = sample(0.6)
        #expect(session.save(changed) == .held)
        #expect(session.save(changed) == .held)
        guard case .saved(brokenCopy: .some) = session.overwriteInvalid(changed) else {
            Issue.record("应当先存副本再写")
            return
        }
        #expect(try box.stored("custom") == changed)
        #expect(try box.count("custom", "corrupt") == 1)
        // 重启后也只是说明原因，不隔离。
        try Data("{ broken".utf8).write(to: box.file("custom"))
        let restarted = box.open().session
        guard case .invalid = restarted.state else {
            Issue.record("应当是读不懂：\(restarted.state)")
            return
        }
        #expect(try box.count("custom", "corrupt") == 1)
    }

    /// 移动硬盘没接：用默认配置运行、不写盘、不在原路径上新建；接上后读入并恢复写盘。
    @Test func missingCustomFolderRecoversWhenItReturns() throws {
        let box = try Sandbox()
        let config = sample(0.5)
        var session = try box.opened(config)
        let custom = box.custom
        _ = try session.move(to: custom, resolution: .ask, config: config)
        try FileManager.default.moveItem(at: box.folder("custom"), to: box.folder("unplugged"))
        // 运行中拔掉：改动先留在内存里。
        let held = sample(0.6)
        #expect(session.save(held) == .held)
        var started = box.open().session
        #expect(started.state == .missing)
        #expect(started.save(sample(0.7)) == .held)
        #expect(!FileManager.default.fileExists(atPath: box.folder("custom").path))
        try FileManager.default.moveItem(at: box.folder("unplugged"), to: box.folder("custom"))
        let data = try Data(contentsOf: box.file("custom"))
        // 一直开着的那个：文件没变，恢复正常，断开期间的改动这时补上。
        #expect(session.external(data, writes: session.writes.value) == nil)
        #expect(session.isDirty(held))
        // 重新启动过的那个：读入文件，换掉默认值。
        #expect(started.external(data, writes: 0) == config)
        #expect(session.save(held) == .saved(brokenCopy: nil))
    }

    /// 自选文件夹不在时恢复默认位置：用默认位置里留下的那份，不拿内存里的默认值盖掉它。
    @Test func restoringDefaultWithoutLoadedConfigUsesOldCopy() throws {
        let box = try Sandbox()
        let config = sample(0.5)
        var session = try box.opened(config)
        _ = try session.move(to: box.custom, resolution: .ask, config: config)
        try FileManager.default.removeItem(at: box.folder("custom"))
        var started = box.open()
        let outcome = try started.session.move(to: box.rules.standardLocation, resolution: .ask,
                                               config: started.config)
        #expect(outcome == .switched(config))
    }

    /// 版本太新的外部内容：不读入，也绝不覆盖。
    @Test func newerExternalContentIsNeverOverwritten() throws {
        let box = try Sandbox()
        var session = try box.opened(sample(0.5))
        let text = Data(#"{"schemaVersion": 99, "profiles": []}"#.utf8)
        try text.write(to: box.file("standard"))
        #expect(session.save(sample(0.6)) == .held)
        #expect(session.state == .newer(found: 99, supported: ConfigMigrator.currentSchemaVersion))
        #expect(try Data(contentsOf: box.file("standard")) == text)
    }

    /// 固定的文件（环境变量或演示模式）：照常读写，不能迁移。
    @Test func fixedFileCannotMove() throws {
        let box = try Sandbox()
        var opened = ConfigSession.open(fixed: box.folder("standard").appendingPathComponent("config-fake.json"))
        #expect(opened.session.save(opened.config) == .saved(brokenCopy: nil))
        #expect(try opened.session.move(to: box.custom, resolution: .ask, config: opened.config) == .alreadyThere)
        #expect(opened.session.location.kind == .fixed)
    }

    /// location.json 读不懂、是相对路径或指回默认文件夹时，都按默认位置处理。
    @Test func uselessPointerIsIgnored() throws {
        let box = try Sandbox()
        let pointer = box.folder("standard").appendingPathComponent(ConfigLocationRules.pointerFileName)
        let back = #"{"configFolder": "\#(box.folder("standard").path)/"}"#
        for text in ["{", #"{"configFolder": "relative"}"#, "{}", back] {
            try Data(text.utf8).write(to: pointer)
            #expect(box.rules.resolve() == box.rules.standardLocation, "\(text)")
        }
    }
}

/// 后台看文件。
struct ConfigFileWatcherTests {
    /// 稳定后才送、只送一次；内容变了再送；文件消失又出现时重新送。
    @Test func sendsOncePerStableChange() throws {
        let box = try Sandbox()
        let (file, writes) = (box.file("custom"), ConfigWriteCounter())
        var probe = ConfigFileProbe()
        #expect(probe.step(file, writes: writes) == nil)
        try Data("one".utf8).write(to: file)
        // 第一次看到变化：可能还没写完，等下一次。
        #expect(probe.step(file, writes: writes) == nil)
        #expect(probe.step(file, writes: writes) == ConfigFileChange(writes: 0, data: Data("one".utf8)))
        #expect(probe.step(file, writes: writes) == nil)
        try Data("three".utf8).write(to: file)
        #expect(probe.step(file, writes: writes) == nil)
        #expect(probe.step(file, writes: writes)?.data == Data("three".utf8))
        // 移动硬盘拔掉又接上：内容没变也要送，主线程靠它恢复写盘。
        let away = box.folder("standard").appendingPathComponent("away.json")
        try FileManager.default.moveItem(at: file, to: away)
        #expect(probe.step(file, writes: writes) == nil)
        try FileManager.default.moveItem(at: away, to: file)
        #expect(probe.step(file, writes: writes) == nil)
        #expect(probe.step(file, writes: writes)?.data == Data("three".utf8))
    }

    /// 定时器能送来内容。
    @Test func timerDeliversContent() async throws {
        let box = try Sandbox()
        try Data("text".utf8).write(to: box.file("custom"))
        let (stream, continuation) = AsyncStream.makeStream(of: ConfigFileChange.self)
        let watcher = ConfigFileWatcher(url: box.file("custom"), writes: ConfigWriteCounter(), interval: 0.01) {
            continuation.yield($0)
        }
        let first = await stream.first { _ in true }
        #expect(first?.data == Data("text".utf8))
        withExtendedLifetime(watcher) {}
    }
}
