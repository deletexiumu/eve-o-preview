// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的 Core 规则（docs/design-reply-translation.md 2～5 节）在共用用例之外的单元测试：
// 语言名与按钮文字、自动取语言的并列、原文的截断与换行、答复解析的边角、行话匹配器的索引规则、
// 舰船短名、候选术语与标色、正向翻译追加的行话钉词、翻译浮窗行的原文语言，以及配置与热键的新键。
// 共用用例覆盖的逐字结果在 SharedReplyFixtureTests.swift。

import Foundation
import Testing
@testable import EVEOPreviewCore

/// 回复翻译的规则。
struct ReplyRulesTests {
    // MARK: - 回复语言

    /// 16 种语言有自称，其余是代码的大写；按钮文字是箭头加大写代码。
    @Test func displayNamesAndChip() {
        #expect(ReplyTargetRules.displayName("zh") == "简体中文")
        #expect(ReplyTargetRules.displayName("pt") == "Português")
        #expect(ReplyTargetRules.displayName("uk") == "Українська")
        #expect(ReplyTargetRules.displayName("fi") == "FI")
        #expect(ReplyTargetRules.chipLabel("ru") == "→ RU")
        #expect(ReplyTargetRules.normalize(" pt_BR ") == "pt")
        #expect(ReplyTargetRules.normalize("abcd") == nil)
        #expect(ReplyTargetRules.normalize("é") == nil)
    }

    /// 自动取语言：只看最后 20 条有效代码；数量相同时取最后出现得更晚的；手动选的与源语言相同也照办。
    @Test func resolveWindowAndTies() {
        let old = Array(repeating: "de", count: 5)
        let recent = old + Array(repeating: "ru", count: 10) + Array(repeating: "fr", count: 10)
        // 最后 20 条是 10 个 ru、10 个 fr：并列，fr 最后出现得更晚。
        #expect(ReplyTargetRules.resolve(source: "zh", replyTo: nil, override: nil, recent: recent) == "fr")
        #expect(ReplyTargetRules.resolve(source: "zh", replyTo: "zh-CN", override: "zh", recent: recent) == "zh")
        #expect(ReplyTargetRules.resolve(source: "zh", replyTo: "zh", override: nil, recent: ["zh", "und!"]) == "en")
    }

    // MARK: - 提示词与解析

    /// 系统提示的最后一行：要核对行时另要求 back 里的术语用原文写法；不要核对行时没有这一句。
    @Test func systemPromptLastLine() {
        let withBack = ReplyPrompt.systemPrompt(source: "zh", target: "ru", backCheck: true)
        #expect(withBack.hasSuffix(
            #"只输出一个 JSON 对象：{"text": "译文", "back": "把译文直译回简体中文，让玩家核对意思"}，不输出其他文字。"#
                + "back 里的术语用「术语」中的原文写法。"))
        let without = ReplyPrompt.systemPrompt(source: "zh", target: "ru", backCheck: false)
        #expect(without.hasSuffix(#"只输出一个 JSON 对象：{"text": "译文"}，不输出其他文字。"#))
        #expect(!without.contains("back"))
    }

    /// 原文按字素截到 500 个；`\r\n` 只换成一个空格；U+2028 也是换行。
    @Test func sourceTextLimits() {
        let emoji = String(repeating: "👍🏽", count: 600)
        #expect(ReplyPrompt.sourceText(emoji).count == ReplyPrompt.maxSourceCharacters)
        #expect(ReplyPrompt.sourceText(" a\r\nb\u{2028}c\n ") == "a b c")
        #expect(ReplyPrompt.sourceText("a\n\nb") == "a  b")
    }

    /// 答复：代码块里的对象能取出；back 不是字符串、为空时当作没有；花括号次序颠倒时格式不对。
    @Test func parseEdges() throws {
        let fenced = "```json\n{\"text\": \"gate camp\\non Jita\", \"back\": 7}\n```"
        #expect(try ReplyPrompt.parse(fenced) == ReplyAnswer(text: "gate camp on Jita", back: nil))
        #expect(try ReplyPrompt.parse(#"{"text":" hi ","back":"  "}"#) == ReplyAnswer(text: "hi", back: nil))
        #expect(throws: TranslationFailure.malformedAnswer) { try ReplyPrompt.parse("}{") }
        #expect(throws: TranslationFailure.malformedAnswer) { try ReplyPrompt.parse(#"{"text": 1}"#) }
    }

    // MARK: - 行话匹配

    /// 自建的小词表：字符键最长优先、词键多词优先、`-` 切成两个词、西里尔字母算字母、结果互不重叠。
    @Test func glossaryIndexRules() {
        let entries = [
            GlossaryEntry(id: "cyno", english: "cyno", names: ["zh": "诱导"], aliases: ["诱导", "cyno", "цино"]),
            GlossaryEntry(id: "covert", english: "covert cyno", names: [:], aliases: ["隐秘诱导", "covert cyno"]),
            GlossaryEntry(id: "camp", english: "gate camp", names: ["zh": "蹲门"], aliases: ["gate-camp"]),
        ]
        let matcher = GlossaryMatcher(entries: entries)
        let text = "隐秘诱导 и цино, covert   cyno at GATE camp"
        let hits = matcher.matches(in: text).map { "\($0.entry.id):\(text[$0.range])" }
        #expect(hits == ["covert:隐秘诱导", "cyno:цино", "covert:covert   cyno", "camp:GATE camp"])
        #expect(GlossaryMatcher.aliasKey("Gate-Camp") == "gate camp")
        #expect(GlossaryMatcher.aliasKey("--") == nil)
        // 两个词之间隔着标点时不算连续。
        #expect(matcher.matches(in: "covert, cyno").map(\.entry.id) == ["cyno"])
    }

    /// 生成的全表：每个别名都能被自己匹配到同一个词条（生成脚本保证别名唯一）。
    @Test func generatedGlossaryAliasesMatchThemselves() {
        for entry in GlossaryData.entries {
            for alias in entry.aliases {
                let hits = GlossaryMatcher.shared.matches(in: alias)
                #expect(hits.count == 1 && hits.first?.entry.id == entry.id, "\(entry.id)：\(alias)")
            }
        }
    }

    // MARK: - 舰船短名与候选术语

    /// 短名：只收以「级」结尾的舰船名，去掉后至少 2 个字；舰船分组不收。
    @Test func shortShipNames() throws {
        let data = try StaticDataFixtures.data()
        #expect(data.shortShip(named: "娜迦")?.id == StaticDataFixtures.nagaShip)
        #expect(data.shortShip(named: "阿施塔特")?.id == StaticDataFixtures.astarte)
        #expect(data.shortShip(named: "娜迦级海军型") == nil)
        #expect(data.shortShipNames["护卫舰"] == nil)
    }

    /// 候选术语：官方名、短名、行话依次排列；英文回复里写法不变的术语丢掉；同一写法只列一次。
    @Test func candidatesWithFixtureData() throws {
        let data = try StaticDataFixtures.data()
        let terms = ReplyTerms.candidates(text: "吉他门口有娜迦和阿施塔特蹲门，Jita 吉他", data: data,
                                          glossary: .shared, target: "en")
        #expect(terms.map(\.source) == ["吉他", "娜迦", "阿施塔特", "蹲门"])
        #expect(terms.map(\.target) == ["Jita", "Naga", "Astarte", "gate camp"])
        #expect(terms.map(\.style) == [.systemHigh, .ship, .ship, .slang])
        // 回复语言不是界面语言时官方名取英文；行话没有这种语言的写法时取英文写法。
        let finnish = ReplyTerms.candidates(text: "娜迦 蹲门", data: data, glossary: .shared, target: "fi")
        #expect(finnish.map(\.target) == ["Naga", "gate camp"])
    }

    /// 标色：边界、大小写、重叠与起点相同时长的优先。
    @Test func highlightRules() {
        let terms = [ReplyTerm(source: "", target: "nv", style: .noVisual),
                     ReplyTerm(source: "", target: "Naga", style: .ship),
                     ReplyTerm(source: "", target: "naga navy", style: .slang)]
        let spans = ReplyTerms.highlight(text: "envoy NAGA navy, nv", terms: terms)
        #expect(spans == [OverlaySpan("envoy ", .translated), OverlaySpan("NAGA navy", .slang),
                          OverlaySpan(", ", .translated), OverlaySpan("nv", .noVisual)])
        #expect(ReplyTerms.highlight(text: "", terms: terms) == [OverlaySpan("", .translated)])
    }

    // MARK: - 正向翻译与浮窗行

    /// 正向翻译的钉词后面追加行话：目标语言有写法才钉；与星图术语重复的写法不再加。
    @Test func forwardPinsAppendGlossary() throws {
        let data = try StaticDataFixtures.data()
        let text = "gate camp in Jita, cyno up"
        let pins = TranslationPrompt.pins(text: text, matches: data.matcher.matches(in: text), target: .zh)
        #expect(pins == [TermPin(source: "Jita", target: "吉他"), TermPin(source: "gate camp", target: "蹲门"),
                         TermPin(source: "cyno", target: "诱导")])
        // 目标语言是英文时行话没有专门写法，不钉。
        let english = TranslationPrompt.pins(text: "蹲门", matches: [], target: .en)
        #expect(english.isEmpty)
    }

    /// 翻译浮窗里阶段是 done 的行带原文语言，其他阶段没有。
    @Test func presenterCarriesSourceLanguage() {
        let formatter = ReplyTestFormatter()
        let done = trItem(1, "привет", phase: .done(text: "你好", sourceLanguage: "ru"))
        #expect(TranslationPresenter.line(done, settings: TranslationSettings(), formatter: formatter)?
            .sourceLanguage == "ru")
        let pending = trItem(2, "привет")
        #expect(TranslationPresenter.line(pending, settings: TranslationSettings(), formatter: formatter)?
            .sourceLanguage == nil)
    }

    // MARK: - 配置与热键

    /// 回复设置：缺键取默认值；语言表的值不是字符串时解码失败；合法的表校验后不变。
    @Test func replySettingsDecodeAndValidate() throws {
        let missing = try JSONDecoder().decode(TranslationSettings.self, from: Data(#"{"enabled":true}"#.utf8))
        #expect(missing.reply == ReplySettings())
        #expect(throws: (any Error).self) {
            try JSONDecoder().decode(ReplySettings.self, from: Data(#"{"targets":{"local":1}}"#.utf8))
        }
        var profile = Profile(name: "P")
        profile.translation.reply.targets = ["local": "RU", "name:intel": "zh-CN"]
        let config = AppConfig(activeProfileID: profile.id, profiles: [profile])
        let result = ConfigValidator.normalized(config)
        #expect(result.clamped.isEmpty)
        #expect(result.config.profiles[0].translation.reply.targets == ["local": "RU", "name:intel": "zh-CN"])
    }

    /// 回复输入的热键排在三个全局热键之后、循环组之前。
    @Test func replyInputPlannedAfterGlobals() {
        var profile = Profile(name: "P")
        profile.hotkeys = GeneralHotkeys(toggleHideAll: ["ctrl+F1"], cycleLoginClients: ["ctrl+F2"],
                                         replyInput: ["ctrl+shift+R"])
        profile.cycleGroups = [CycleGroup(id: "g", name: "G", forwardHotkeys: ["ctrl+F3"])]
        let plan = HotkeyPlanner.plan(for: profile)
        #expect(plan.bindings.map(\.action) == [.toggleHideAll, .cycleLoginClients, .replyInput,
                                                .cycle(groupID: "g", direction: .forward)])
        #expect(Profile(name: "New").hotkeys.replyInput.isEmpty)
    }
}

/// 测试用的翻译浮窗格式器。
struct ReplyTestFormatter: TranslationLineFormatting {
    func time(_ utc: Double) -> String { "00:00" }
    var pending: String { "…" }
    var failed: String { "×" }
}
