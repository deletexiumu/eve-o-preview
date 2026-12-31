// SPDX-License-Identifier: GPL-3.0-or-later
//
// ConfigSession 用到的状态与结果类型（docs/design-config-location.md 第 2～4 节），与 Windows 版一一对应。

import Foundation

/// 配置文件现在的状态。除了 `ready` 都会显示在设置窗口顶部。
public enum ConfigFileState: Sendable, Equatable {
    /// 正常。
    case ready
    /// 自选文件夹里没有配置文件（移动硬盘没接、网络盘没连上、还没同步下来）。
    case missing
    /// 内容读不懂，关联值是解析器给的说明（英文，通常带行列号）。
    case invalid(String)
    /// 来自更新的版本。
    case newer(found: Int, supported: Int)
    /// 启动时读或隔离文件失败。
    case unreadable(ConfigError)
}

/// 一次保存的结果。
public enum ConfigSaveOutcome: Sendable, Equatable {
    /// 没有要写的。
    case unchanged
    /// 已写入；写之前隔离了读不懂的外部改动时，关联值是它的新位置。
    case saved(brokenCopy: URL?)
    /// 文件现在不能写（见 `ConfigFileState`），改动只在内存里。
    case held
    /// 文件已被别的程序改过且内容有效：以它为准，调用方应换上这份配置。
    case adopted(AppConfig)
    /// 写失败。
    case failed(ConfigError)
}

/// 目标文件夹里已有配置时怎么办。
public enum ConfigMoveResolution: Sendable, CaseIterable {
    /// 还没问过用户。
    case ask
    /// 使用那份配置。
    case useExisting
    /// 用当前设置覆盖。
    case overwrite
}

/// 迁移的结果。
public enum ConfigMoveOutcome: Sendable, Equatable {
    /// 已经在那里了。
    case alreadyThere
    /// 目标文件夹里已有配置，要用户选。
    case conflict
    /// 已迁移，当前的配置写到了新位置。
    case moved
    /// 已换到新位置并使用那里的配置，调用方应换上它。
    case switched(AppConfig)
}

/// 迁移失败的原因。失败时仍用原来的位置。
public enum ConfigMoveError: Error, Sendable, Equatable {
    /// 目标文件夹里的 config.json 不是本应用的，不能覆盖。
    case foreign
    /// 目标文件夹里的配置读不懂，不能使用。
    case invalid(String)
    /// 目标文件夹里的配置来自更新的版本，不能使用也不能覆盖。
    case newer(found: Int, supported: Int)
    /// 读写失败。
    case file(ConfigError)
}

/// 配置文件的内容能不能用。
enum ConfigContent {
    /// 有效，已迁移到当前版本并校验。
    case valid(AppConfig)
    /// 读不懂，关联值是给改文件的人看的说明。
    case invalid(String)
    /// 来自更新的版本。
    case newer(found: Int, supported: Int)

    /// 判断一份内容。
    init(_ data: Data) {
        do {
            let decoded = try ConfigMigrator.decode(data)
            self = .valid(ConfigValidator.normalized(decoded.config).config)
        } catch {
            if case .newerSchema(let found, let supported) = error {
                self = .newer(found: found, supported: supported)
            } else {
                self = .invalid(Self.parserDetail(data) ?? "\(error)")
            }
        }
    }

    /// 解析器给的原始说明：行列号或出错的字段是改文件的人最需要的。
    /// `ConfigError` 里的说明带中文前缀，只适合写日志。
    private static func parserDetail(_ data: Data) -> String? {
        let text = ConfigMigrator.withoutBOM(data)
        do {
            // 先查语法：这里的错误带行列号。
            _ = try JSONSerialization.jsonObject(with: text)
        } catch {
            let info = (error as NSError).userInfo
            return info[NSDebugDescriptionErrorKey] as? String ?? error.localizedDescription
        }
        do {
            _ = try JSONDecoder().decode(AppConfig.self, from: text)
            return nil
        } catch let error as DecodingError {
            return describe(error)
        } catch {
            return error.localizedDescription
        }
    }

    /// 结构不符时说出是哪个字段，如 `profiles.0.name: Expected to decode String but found number instead.`。
    private static func describe(_ error: DecodingError) -> String? {
        let context: DecodingError.Context
        var path: [any CodingKey]
        switch error {
        case .typeMismatch(_, let found), .valueNotFound(_, let found), .dataCorrupted(let found):
            (context, path) = (found, found.codingPath)
        case .keyNotFound(let key, let found):
            // 缺少的键不在 codingPath 里，补上。
            (context, path) = (found, found.codingPath + [key])
        @unknown default:
            return nil
        }
        let field = path.map { $0.intValue.map(String.init) ?? $0.stringValue }.joined(separator: ".")
        return field.isEmpty ? context.debugDescription : "\(field): \(context.debugDescription)"
    }

    /// 是不是本应用的配置：有 schemaVersion 与 profiles 两个键。改坏了、解析不了的看原文里有没有这两个词。
    static func isOurs(_ data: Data) -> Bool {
        let text = ConfigMigrator.withoutBOM(data)
        if let value = try? JSONSerialization.jsonObject(with: text) {
            guard let object = value as? [String: Any] else { return false }
            return object["schemaVersion"] != nil && object["profiles"] != nil
        }
        let raw = String(decoding: text, as: UTF8.self)
        return raw.contains("\"schemaVersion\"") && raw.contains("\"profiles\"")
    }
}
