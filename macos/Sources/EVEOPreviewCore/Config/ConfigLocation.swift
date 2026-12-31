// SPDX-License-Identifier: GPL-3.0-or-later
//
// config.json 放在哪里（docs/design-config-location.md 第 2 节），对应 Windows 版的 config_location。
// macOS 只有两种位置：默认文件夹，与用户自选的文件夹（默认文件夹里的 location.json 记着它的绝对路径）。
// 没有「应用所在文件夹」：.app 包里的文件会破坏签名，更新时也会被整个换掉。
// 环境变量 EVEO_CONFIG_PATH 与演示模式指定的文件是固定的，不能迁移。
// 这里只有规则与 location.json 的读写，配置本身的读写在 ConfigSession。

import Foundation

/// 配置文件的一个位置。
public struct ConfigLocation: Sendable, Equatable {
    /// 位置的种类。
    public enum Kind: String, Sendable {
        /// 默认文件夹。
        case standard
        /// 用户自选的文件夹。
        case custom
        /// 由环境变量或演示模式指定，不能迁移。
        case fixed
    }

    /// 种类。
    public let kind: Kind
    /// 配置文件的完整路径。
    public let fileURL: URL

    /// 指定种类与文件。
    init(kind: Kind, fileURL: URL) {
        self.kind = kind
        self.fileURL = fileURL
    }

    /// 某个文件夹里的 config.json。经过路径重建 URL：末尾有没有斜杠都得到相等的值。
    init(kind: Kind, folder: URL) {
        let folder = URL(fileURLWithPath: folder.path, isDirectory: true)
        self.init(kind: kind, fileURL: folder.appendingPathComponent(ConfigLocationRules.configFileName,
                                                                     isDirectory: false))
    }

    /// 固定在一个文件上。
    public static func fixed(_ fileURL: URL) -> ConfigLocation {
        ConfigLocation(kind: .fixed, fileURL: fileURL)
    }

    /// 所在的文件夹。
    public var folder: URL { fileURL.deletingLastPathComponent() }

    /// 是不是同一个文件夹：大小写与符号链接不同时也认得出来。
    func isSameFolder(as other: ConfigLocation) -> Bool {
        ConfigLocationRules.isSameFolder(folder, other.folder)
    }
}

/// 确定与记录位置的规则。
public struct ConfigLocationRules: Sendable {
    /// 配置文件的名字，各个位置都一样。
    public static let configFileName = "config.json"
    /// 记着自选文件夹的文件名，在默认文件夹里。
    public static let pointerFileName = "location.json"

    /// location.json 的内容，键名与 Windows 相同。
    private struct Pointer: Codable {
        /// 自选文件夹的绝对路径。
        var configFolder: String
    }

    /// 默认文件夹。
    private let defaultFolder: URL

    /// 用默认文件夹建规则。
    public init(defaultFolder: URL) {
        self.defaultFolder = defaultFolder
    }

    /// 默认位置。
    public var standardLocation: ConfigLocation { ConfigLocation(kind: .standard, folder: defaultFolder) }

    /// 启动时确定位置：location.json 里有绝对路径时用它，否则用默认文件夹。
    ///
    /// 读不懂的记录与相对路径忽略：相对路径会随启动方式指向不同的地方。
    public func resolve() -> ConfigLocation {
        guard let data = try? Data(contentsOf: pointerURL),
              let pointer = try? JSONDecoder().decode(Pointer.self, from: data),
              pointer.configFolder.hasPrefix("/") else { return standardLocation }
        return classify(URL(fileURLWithPath: pointer.configFolder, isDirectory: true))
    }

    /// 用户选的文件夹算哪一种：正好选中默认文件夹时按默认处理，免得同一个地方有两种记法。
    public func classify(_ folder: URL) -> ConfigLocation {
        Self.isSameFolder(folder, defaultFolder) ? standardLocation : ConfigLocation(kind: .custom, folder: folder)
    }

    /// 把位置记下来，下次启动按它找配置。写一个文件或删一个文件，失败时原来的记录不变。
    public func commit(_ target: ConfigLocation) throws {
        guard target.kind == .custom else {
            try Self.removeIfExists(pointerURL)
            return
        }
        let encoder = JSONEncoder()
        // 不转义斜杠，用户打开看时是普通的路径。
        encoder.outputFormatting = [.prettyPrinted, .withoutEscapingSlashes]
        let data = try encoder.encode(Pointer(configFolder: target.folder.path))
        try FileManager.default.createDirectory(at: defaultFolder, withIntermediateDirectories: true)
        try data.write(to: pointerURL, options: [.atomic])
    }

    /// location.json 的位置。
    private var pointerURL: URL {
        defaultFolder.appendingPathComponent(Self.pointerFileName, isDirectory: false)
    }

    /// 删除一个文件；本来就没有也算成功。
    static func removeIfExists(_ url: URL) throws {
        do {
            try FileManager.default.removeItem(at: url)
        } catch let error as CocoaError where error.code == .fileNoSuchFile {
            return
        }
    }

    /// 两个路径是不是同一个文件夹。
    static func isSameFolder(_ first: URL, _ second: URL) -> Bool {
        canonicalPath(first) == canonicalPath(second)
    }

    /// 规范化的路径：解开符号链接，大小写按磁盘上的写法；文件夹不存在时原样返回。只用来比较。
    private static func canonicalPath(_ url: URL) -> String {
        let values = try? url.resolvingSymlinksInPath().resourceValues(forKeys: [.canonicalPathKey])
        return values?.canonicalPath ?? url.standardizedFileURL.path
    }
}
