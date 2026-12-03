// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的一致性测试：读 shared/fixtures/reply/cases.json，逐组断言（docs/design-reply-translation.md 10 节）。
// Windows 端的对应测试是 windows/crates/eveo-core/tests/shared_reply.rs。JSON 的结构写在 shared/fixtures/reply/README.md。
// - normalize、channelKey、resolve：回复语言的规则（ReplyTargetRules）。
// - prompt、parse：提示词的逐字结果与答复的解析（ReplyPrompt）。
// - glossary：用生成的行话对照表（GlossaryData.entries）匹配。
// - candidates：用仓库里的 shared/static/eve-static.json 与行话对照表；用例写 staticData: false 时不用星图数据。
// - highlight：译文的分段（ReplyTerms.highlight）。
// - restore：核对行里的术语换回原文写法（ReplyTerms.restore）。

import Foundation
import Testing
@testable import EVEOPreviewCore

/// 与 Windows 版共用的回复翻译用例。
struct SharedReplyFixtureTests {
    /// 一个用例：JSON 对象。
    private typealias Case = [String: Any]

    /// 仓库根目录。本文件在 macos/Tests/EVEOPreviewCoreTests，往上 4 级。
    private static let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().deletingLastPathComponent()

    /// 读用例文件。
    private static func load() throws -> [String: Any] {
        let url = root.appendingPathComponent("shared/fixtures/reply/cases.json")
        let data = try #require(try? Data(contentsOf: url), "找不到 \(url.path)")
        return try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any], "cases.json 格式不对")
    }

    /// 仓库里的星图数据（约 750 KB），解码一次后共用。
    private static let staticData: EVEStaticData? = {
        let url = root.appendingPathComponent("shared/static/eve-static.json")
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? EVEStaticData.decode(data)
    }()

    /// 读一组用例；组不存在或为空时记一个问题，免得用例文件改名后测试悄悄变成空跑。
    private static func group(_ all: [String: Any], _ key: String) -> [Case] {
        let cases = all[key] as? [Case] ?? []
        if cases.isEmpty { Issue.record("缺少 \(key)") }
        return cases
    }

    /// 用例的名字。
    private static func name(_ item: Case) -> String {
        item["name"] as? String ?? "?"
    }

    /// 字符串字段；null 或缺失时为 nil。
    private static func text(_ value: Any?) -> String? {
        value as? String
    }

    /// 样式写成用例里的名字：OverlaySpanStyle 的 case 名（小驼峰）。
    private static func styleName(_ style: OverlaySpanStyle) -> String {
        String(describing: style)
    }

    /// 由用例里的名字找样式。只认回复翻译会用到的样式；遇到别的名字说明用例写错了。
    private static func style(named raw: String) -> OverlaySpanStyle? {
        let known: [OverlaySpanStyle] = [.systemHigh, .systemLow, .systemNull, .systemUnknown, .ship, .clear,
                                         .noVisual, .slang, .translated]
        return known.first { styleName($0) == raw }
    }

    /// 把候选术语、分段写成与用例相同的形状（JSON 对象的数组），再与期望值比较。
    private static func same(_ actual: [[String: String]], _ expected: Any?) -> Bool {
        guard let expected = expected as? [[String: Any]], expected.count == actual.count else { return false }
        return zip(actual, expected).allSatisfy { lhs, rhs in
            lhs.count == rhs.count && lhs.allSatisfy { rhs[$0.key] as? String == $0.value }
        }
    }

    /// normalize：语言代码的规范化。输入与期望都可以是 null。
    @Test func normalizeCases() throws {
        for item in Self.group(try Self.load(), "normalize") {
            #expect(ReplyTargetRules.normalize(Self.text(item["input"])) == Self.text(item["expect"]), "\(Self.name(item))")
        }
    }

    /// channelKey：频道键。频道按配置文件的写法解码，id 可缺。
    @Test func channelKeyCases() throws {
        for item in Self.group(try Self.load(), "channelKey") {
            let data = try JSONSerialization.data(withJSONObject: item["channels"] ?? [])
            let channels = try JSONDecoder().decode([ChannelRef].self, from: data)
            #expect(ReplyTargetRules.channelKey(channels: channels) == Self.text(item["expect"]), "\(Self.name(item))")
        }
    }

    /// resolve：回复语言的四条规则。recent 是旧的在前的代码数组；replyTo 与 override 可以是 null。
    @Test func resolveCases() throws {
        for item in Self.group(try Self.load(), "resolve") {
            let actual = ReplyTargetRules.resolve(source: Self.text(item["source"]) ?? "",
                                                  replyTo: Self.text(item["replyTo"]),
                                                  override: Self.text(item["override"]),
                                                  recent: item["recent"] as? [String] ?? [])
            #expect(actual == Self.text(item["expect"]), "\(Self.name(item))")
        }
    }

    /// prompt：系统提示与用户消息逐字相同，ids 为空。
    @Test func promptCases() throws {
        for item in Self.group(try Self.load(), "prompt") {
            // 样式不进提示词，随便取一个。
            let terms = (item["terms"] as? [[String: Any]] ?? []).map {
                ReplyTerm(source: Self.text($0["source"]) ?? "", target: Self.text($0["target"]) ?? "", style: .slang)
            }
            let source = Self.text(item["source"]) ?? ""
            let target = Self.text(item["target"]) ?? ""
            let backCheck = item["backCheck"] as? Bool ?? false
            let content = ReplyPrompt.content(text: Self.text(item["text"]) ?? "", terms: terms, source: source,
                                              target: target, backCheck: backCheck)
            let expect = item["expect"] as? [String: Any] ?? [:]
            #expect(content.system == Self.text(expect["system"]), "\(Self.name(item))：system")
            #expect(content.user == Self.text(expect["user"]), "\(Self.name(item))：user")
            // 回复只有一句，没有消息编号。
            #expect(content.ids.isEmpty, "\(Self.name(item))：ids")
            #expect(ReplyPrompt.systemPrompt(source: source, target: target, backCheck: backCheck) == content.system)
        }
    }

    /// parse：答复的解析，失败只有 malformedAnswer 一种。
    @Test func parseCases() throws {
        for item in Self.group(try Self.load(), "parse") {
            let answer = Self.text(item["answer"]) ?? ""
            // 成功写成 {"text", "back"}，失败写成失败的名字；其他种类的失败不应出现。
            let result = Result { () throws(TranslationFailure) -> ReplyAnswer in try ReplyPrompt.parse(answer) }
            switch result {
            case .success(let parsed):
                let expect = try #require(item["expect"] as? [String: Any], "\(Self.name(item))：不应成功")
                #expect(parsed.text == Self.text(expect["text"]), "\(Self.name(item))")
                #expect(parsed.back == Self.text(expect["back"]), "\(Self.name(item))")
            case .failure(let failure):
                #expect(failure == .malformedAnswer, "\(Self.name(item))")
                #expect(Self.text(item["expect"]) == "malformedAnswer", "\(Self.name(item))：不应失败")
            }
        }
    }

    /// glossary：用生成的行话对照表匹配，核对每处的词条与原文里的写法。
    @Test func glossaryCases() throws {
        for item in Self.group(try Self.load(), "glossary") {
            let input = Self.text(item["text"]) ?? ""
            let actual = GlossaryMatcher.shared.matches(in: input).map {
                ["id": $0.entry.id, "text": String(input[$0.range])]
            }
            #expect(Self.same(actual, item["expect"]), "\(Self.name(item))：\(actual)")
        }
    }

    /// candidates：用仓库里的星图数据与行话对照表算候选术语，顺序有意义。
    @Test func candidatesCases() throws {
        let data = try #require(Self.staticData, "读不到 shared/static/eve-static.json")
        for item in Self.group(try Self.load(), "candidates") {
            // staticData 缺省为 true；为 false 时模拟星图数据读不了的情形。
            let useData = item["staticData"] as? Bool ?? true
            let found = ReplyTerms.candidates(text: Self.text(item["text"]) ?? "", data: useData ? data : nil,
                                              glossary: .shared, target: Self.text(item["target"]) ?? "")
            let actual = found.map { ["source": $0.source, "target": $0.target, "style": Self.styleName($0.style)] }
            #expect(Self.same(actual, item["expect"]), "\(Self.name(item))：\(actual)")
        }
    }

    /// highlight：译文按候选的写法分段，文字与样式都要相同，顺序有意义。
    @Test func highlightCases() throws {
        for item in Self.group(try Self.load(), "highlight") {
            // 用例只给译文写法与样式；标色不看原文写法，留空。
            let terms = try (item["terms"] as? [[String: Any]] ?? []).map { term in
                let raw = Self.text(term["style"]) ?? ""
                let style = try #require(Self.style(named: raw), "不认识的样式 \(raw)")
                return ReplyTerm(source: "", target: Self.text(term["target"]) ?? "", style: style)
            }
            let spans = ReplyTerms.highlight(text: Self.text(item["text"]) ?? "", terms: terms)
            let actual = spans.map { ["text": $0.text, "style": Self.styleName($0.style)] }
            #expect(Self.same(actual, item["expect"]), "\(Self.name(item))：\(actual)")
        }
    }

    /// restore：核对行里候选的译文写法换回原文写法，结果是字符串。
    @Test func restoreCases() throws {
        for item in Self.group(try Self.load(), "restore") {
            // 用例只给两种写法；还原不看样式，随便取一个。
            let terms = (item["terms"] as? [[String: Any]] ?? []).map {
                ReplyTerm(source: Self.text($0["source"]) ?? "", target: Self.text($0["target"]) ?? "", style: .slang)
            }
            let actual = ReplyTerms.restore(text: Self.text(item["text"]) ?? "", terms: terms)
            #expect(actual == Self.text(item["expect"]), "\(Self.name(item))：\(actual)")
        }
    }
}
