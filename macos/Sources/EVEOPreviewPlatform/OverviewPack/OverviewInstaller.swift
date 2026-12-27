// SPDX-License-Identifier: GPL-3.0-or-later
//
// 把自带的总览放进 EVE 的总览文件夹（docs/design-overview-pack.md 第 4、5 节），对应 Windows 的 eveo-app-core/src/overview.rs。
// 规则在 Core 的 OverviewRules，这里只读写文件。清单与成品由 build-app.sh 复制进应用包的 Resources/overview/，
// 在签名之前放入；swift run 时从仓库的 shared/static/overview/ 读。
//
// 全部读写在一个专用的串行队列上做：第一次读「文稿」时系统弹权限提示，opendir 会一直等到用户回答，
// 不能占住 Swift 并发的线程池。写入分两种，都先写临时文件：
// - 目标原来不存在：用 renamex_np 加 RENAME_EXCL 改名，用户刚好同时导出了同名文件时系统报错，不会覆盖；
// - 目标是发布过的旧版：替换前再读一次散列，变了就放弃。

import CryptoKit
import Foundation
import EVEOPreviewCore

/// 自带总览的核对与写入。
public final class OverviewInstaller: OverviewInstalling {
    public let manifest: OverviewManifest
    /// 读写文件的队列。
    private let queue = DispatchQueue(label: "EVEOPreview.Overview", qos: .utility)
    private let log = PlatformLog.logger("Overview")

    /// 读清单；缺文件或读不懂时按一份都没有处理，状态显示为读写失败。
    public init() {
        if let url = BundleStaticDataProvider.bundledFile(named: "overview/manifest.json"),
           let data = try? Data(contentsOf: url),
           let manifest = try? JSONDecoder().decode(OverviewManifest.self, from: data) {
            self.manifest = manifest
        } else {
            manifest = OverviewManifest()
            log.error("应用包里没有自带总览的清单")
        }
    }

    public func sync(_ request: OverviewRequest) async -> OverviewReport {
        await withCheckedContinuation { continuation in
            queue.async { continuation.resume(returning: self.syncAll(request)) }
        }
    }

    // MARK: - 核对

    /// 逐份核对，合成一个结果。
    private func syncAll(_ request: OverviewRequest) -> OverviewReport {
        if request.enabled { Self.removeStaleTemporaries(in: request.eveDirectory) }
        let statuses = manifest.packs.map { pack -> OverviewStatus in
            do {
                return try sync(pack, request)
            } catch {
                // 只记错误的域与代码：系统给的描述里有完整路径，路径里有用户名。
                let nsError = error as NSError
                log.error("自带总览没有放好：\(nsError.domain, privacy: .public) \(nsError.code)")
                return .failed
            }
        }
        guard let index = OverviewRules.worst(statuses) else { return OverviewReport(status: .failed, name: "") }
        return OverviewReport(status: statuses[index], name: manifest.packs[index].name)
    }

    /// 核对一份总览，需要时写入，返回写入之后的状态。
    private func sync(_ pack: OverviewManifest.Pack, _ request: OverviewRequest) throws -> OverviewStatus {
        let folder = Self.access(to: request.eveDirectory)
        let directory = URL(fileURLWithPath: request.eveDirectory, isDirectory: true)
            .appendingPathComponent(OverviewRules.overviewFolderName, isDirectory: true)
        let target = directory.appendingPathComponent(pack.fileName)
        let hash = folder == .found ? try Self.hash(of: target) : nil
        let (status, write) = OverviewRules.plan(folder: folder, file: hash, enabled: request.enabled,
                                                 released: pack.released)
        guard write != .none else { return status }
        guard let source = BundleStaticDataProvider.bundledFile(named: "overview/" + pack.file) else {
            throw CocoaError(.fileNoSuchFile)
        }
        let data = try Data(contentsOf: source)
        if write == .create {
            try Self.create(target, data: data)
        } else {
            try Self.replace(target, data: data, expected: hash)
        }
        log.info("自带总览已放进总览文件夹")
        return .current
    }

    // MARK: - 读写文件

    /// 临时文件名的开头与结尾。
    private static let temporaryPrefix = ".eveo-overview-"
    private static let temporarySuffix = ".tmp"
    /// 临时文件放了这么多秒就是以前留下的。
    private static let staleAge: TimeInterval = 600

    /// 删掉以前写到一半被结束时留下的临时文件。只删自己的名字、而且放了一阵的，不碰另一个进程正在写的。
    private static func removeStaleTemporaries(in eveDirectory: String) {
        let directory = URL(fileURLWithPath: eveDirectory, isDirectory: true)
            .appendingPathComponent(OverviewRules.overviewFolderName, isDirectory: true)
        let files = (try? FileManager.default.contentsOfDirectory(
            at: directory, includingPropertiesForKeys: [.contentModificationDateKey])) ?? []
        for file in files where file.lastPathComponent.hasPrefix(temporaryPrefix)
            && file.lastPathComponent.hasSuffix(temporarySuffix) {
            let modified = try? file.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate
            guard let modified, Date().timeIntervalSince(modified) > staleAge else { continue }
            try? FileManager.default.removeItem(at: file)
        }
    }

    /// `EVE` 文件夹的情况。不用 `fileExists`：没有权限时它也返回假，与文件夹不存在分不开。
    private static func access(to path: String) -> OverviewFolderAccess {
        if let dir = opendir(path) {
            closedir(dir)
            return .found
        }
        return errno == EACCES || errno == EPERM ? .denied : .missing
    }

    /// 文件的 SHA-256，小写十六进制；文件不存在时返回 nil，读不了时抛错。
    private static func hash(of url: URL) throws -> String? {
        do {
            let digest = SHA256.hash(data: try Data(contentsOf: url))
            return digest.map { String(format: "%02x", $0) }.joined()
        } catch CocoaError.fileReadNoSuchFile {
            return nil
        }
    }

    /// 写一个原来不存在的文件；期间别人建了同名文件时抛错，不覆盖。
    private static func create(_ target: URL, data: Data) throws {
        let directory = target.deletingLastPathComponent()
        // 只建 Overview 这一级：EVE 文件夹不在时应当失败，而不是凭空建出来。
        if mkdir(directory.path, 0o755) != 0, errno != EEXIST { throw posixError() }
        let temporary = try writeTemporary(in: directory, data: data)
        defer { try? FileManager.default.removeItem(at: temporary) }
        guard renamex_np(temporary.path, target.path, UInt32(RENAME_EXCL)) != 0 else { return }
        let error = posixError()
        // 文件系统不支持 RENAME_EXCL（部分外置盘与网络盘）：直接写目标，仍然只在它不存在时创建。
        guard error.code == .ENOTSUP || error.code == .EINVAL else { throw error }
        try data.write(to: target, options: .withoutOverwriting)
    }

    /// 替换发布过的旧版。`expected` 是判断时的散列，替换前变了就抛错，下个时机重新判断。
    private static func replace(_ target: URL, data: Data, expected: String?) throws {
        let temporary = try writeTemporary(in: target.deletingLastPathComponent(), data: data)
        defer { try? FileManager.default.removeItem(at: temporary) }
        guard try hash(of: target) == expected else { throw POSIXError(.EEXIST) }
        guard rename(temporary.path, target.path) == 0 else { throw posixError() }
    }

    /// 在总览文件夹里写一个临时文件并刷到磁盘。以 `.` 开头、以 `.tmp` 结尾，不会出现在游戏的导入列表里。
    private static func writeTemporary(in directory: URL, data: Data) throws -> URL {
        let url = directory.appendingPathComponent(temporaryPrefix + UUID().uuidString + temporarySuffix)
        do {
            try data.write(to: url, options: .withoutOverwriting)
            let handle = try FileHandle(forWritingTo: url)
            defer { try? handle.close() }
            try handle.synchronize()
            return url
        } catch {
            // 磁盘满等原因写到一半：不留下半个临时文件。
            try? FileManager.default.removeItem(at: url)
            throw error
        }
    }

    /// 当前的 `errno`。
    private static func posixError() -> POSIXError {
        POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
    }
}
