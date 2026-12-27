// SPDX-License-Identifier: GPL-3.0-or-later
//
// 自带总览的一致性测试：读 shared/fixtures/overview/cases.json，逐组断言。
// Windows 端的对应测试是 windows/crates/eveo-core/tests/shared_overview.rs，格式说明见该目录的 README.md。
// 文件夹位置的用例两端各一份（路径的写法不同），这里跑 macos 那份。

import CryptoKit
import Foundation
import Testing
import EVEOPreviewCore

/// 与 Windows 版共用的文件夹、判断与合并用例，以及仓库里的清单。
struct SharedOverviewFixtureTests {
    /// cases.json 的顶层。
    private struct File: Decodable {
        /// 两端各一份的位置用例；Windows 那份不读。
        struct Folders: Decodable { var macos: [FolderCase] }
        var folders: Folders
        var plans: [PlanCase]
        var worst: [WorstCase]
    }

    /// 总览文件夹的位置。
    private struct FolderCase: Decodable {
        var name: String
        var configured: String?
        var documents: String
        var expected: String
    }

    /// 状态与要做的写入。
    private struct PlanCase: Decodable {
        var name: String
        var folder: OverviewFolderAccess
        var file: String?
        var enabled: Bool
        var released: [String]
        var status: OverviewStatus
        var write: OverviewWrite
    }

    /// 几份总览合起来显示哪一份。
    private struct WorstCase: Decodable {
        var name: String
        var statuses: [OverviewStatus]
        var index: Int
    }

    /// 读仓库里的一个文件。本文件在 macos/Tests/EVEOPreviewCoreTests，往上 4 级是仓库根目录。
    private static func read(_ path: String) throws -> Data {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        return try #require(try? Data(contentsOf: root.appendingPathComponent(path)), "找不到 \(path)")
    }

    private static func load() throws -> File {
        try JSONDecoder().decode(File.self, from: read("shared/fixtures/overview/cases.json"))
    }

    /// 总览文件夹的位置。
    @Test func folderCases() throws {
        let cases = try Self.load().folders.macos
        #expect(!cases.isEmpty)
        for item in cases {
            let actual = OverviewRules.overviewDirectory(configured: item.configured, documents: item.documents)
            #expect(actual == item.expected, "\(item.name)")
        }
    }

    /// 状态与要做的写入。
    @Test func planCases() throws {
        let cases = try Self.load().plans
        #expect(!cases.isEmpty)
        for item in cases {
            let actual = OverviewRules.plan(folder: item.folder, file: item.file, enabled: item.enabled,
                                            released: item.released)
            #expect(actual.status == item.status && actual.write == item.write, "\(item.name)：\(actual)")
        }
    }

    /// 几份总览合起来显示最需要留意的一份；没有总览时没有结果。
    @Test func worstCases() throws {
        let cases = try Self.load().worst
        #expect(!cases.isEmpty)
        for item in cases {
            #expect(OverviewRules.worst(item.statuses) == item.index, "\(item.name)")
        }
        #expect(OverviewRules.worst([]) == nil)
    }

    /// 仓库里的清单读得出来，每一份成品的散列是 released 的最后一项。
    @Test func bundledManifest() throws {
        let manifest = try JSONDecoder().decode(OverviewManifest.self,
                                                from: Self.read("shared/static/overview/manifest.json"))
        #expect(!manifest.version.isEmpty && !manifest.tabs.isEmpty && !manifest.packs.isEmpty)
        for pack in manifest.packs {
            let data = try Self.read("shared/static/overview/" + pack.file)
            let hash = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
            #expect(pack.released.last == hash, "\(pack.name)")
        }
    }
}
