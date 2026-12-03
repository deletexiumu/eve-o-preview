// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的状态机与输入条的内容（docs/design-reply-translation.md 6 节、7.1 节、10 节「控制器的状态机」）：
// 提交、取消、旧代次的结果、自动复制、缓存的预填、失败。macOS 的控制器只执行 ReplySession 给出的动作，
// 所以这里的用例就是控制器的状态机测试。「失败不改翻译队列的状态」由控制器的结构保证：回复用自己的任务与代次，
// 不调 TranslationQueue；这里另核对预填的条目存进 TranslationCache 后能被回显命中。

import Foundation
import Testing
@testable import EVEOPreviewCore

/// 回复翻译的状态机。
struct ReplySessionTests {
    /// 测试用的结果：原文 hi，译文 привет，核对行「你好」，回复语言 ru。
    private func result(back: String? = "你好") -> ReplyResult {
        ReplyResult(source: "hi", text: "привет", back: back, target: "ru", spans: [OverlaySpan("привет", .translated)])
    }

    /// 打开编辑、写草稿并提交：草稿去首尾空白后为空时不提交；提交后代次加 1，状态是 translating。
    @Test func submitFlow() {
        var session = ReplySession()
        session.begin(replyTo: "ru")
        #expect(session.isEditing && session.replyTo == "ru")
        session.updateDraft("   ")
        #expect(session.submittableSource == nil)
        session.updateDraft("  hi \n")
        let source = try? #require(session.submittableSource)
        #expect(source == "hi")
        let generation = session.start(source: "hi")
        #expect(generation == 1 && session.state == .translating(source: "hi"))
        // 在途时不再提交（编辑框只读，Enter 不做任何事）。
        #expect(session.submittableSource == nil)
    }

    /// 自动复制且回到游戏：复制译文、关掉编辑窗口、清空草稿与 replyTo，并预填缓存。
    @Test func successWithAutoCopyAndReturn() {
        var session = ReplySession()
        session.begin(replyTo: "ru")
        session.updateDraft("hi")
        let generation = session.start(source: "hi")
        let finish = session.finish(generation: generation, outcome: .success(result()), autoCopy: true,
                                    returnToGame: true)
        let prefill = ReplyPrefill(original: "привет", translation: TranslatedText(text: "你好", sourceLanguage: "ru"))
        #expect(finish == .done(copyText: "привет", closeEditor: true, prefill: prefill))
        #expect(!session.isEditing && session.draft.isEmpty && session.replyTo == nil)
        guard case .done(let done) = session.state else {
            Issue.record("应是 done")
            return
        }
        #expect(done.isCopied)
    }

    /// 不自动复制：不复制、编辑窗口不关；之后点「复制」才标 isCopied。没有 back 时预填「译文 → 原文」。
    @Test func successWithoutAutoCopy() {
        var session = ReplySession()
        session.begin(replyTo: nil)
        session.updateDraft("hi")
        let generation = session.start(source: "hi")
        let finish = session.finish(generation: generation, outcome: .success(result(back: nil)), autoCopy: false,
                                    returnToGame: true)
        // 关了核对行或模型没给 back：缓存里存这次请求的原文，回显直接显示用户自己写的那句话。
        let prefill = ReplyPrefill(original: "привет", translation: TranslatedText(text: "hi", sourceLanguage: "ru"))
        #expect(finish == .done(copyText: nil, closeEditor: false, prefill: prefill))
        #expect(session.isEditing && session.draft.isEmpty)
        #expect(session.copy() == "привет")
        if case .done(let done) = session.state { #expect(done.isCopied) } else { Issue.record("应是 done") }
    }

    /// 自动复制但不回到游戏：复制，编辑窗口仍开着。
    @Test func autoCopyWithoutReturn() {
        var session = ReplySession()
        session.begin(replyTo: nil)
        let generation = session.start(source: "hi")
        let finish = session.finish(generation: generation, outcome: .success(result()), autoCopy: true,
                                    returnToGame: false)
        guard case .done(let copyText, let closeEditor, _) = finish else {
            Issue.record("应成功")
            return
        }
        #expect(copyText == "привет" && !closeEditor && session.isEditing)
    }

    /// 失败：状态变 failed，草稿与编辑窗口都不动；重试用同一句原文。
    @Test func failureKeepsDraftAndEditing() {
        var session = ReplySession()
        session.begin(replyTo: nil)
        session.updateDraft("hi")
        let generation = session.start(source: "hi")
        let finish = session.finish(generation: generation, outcome: .failure(.network("x")), autoCopy: true,
                                    returnToGame: true)
        #expect(finish == .failed)
        #expect(session.state == .failed(source: "hi", failure: .network("x")))
        #expect(session.isEditing && session.draft == "hi" && session.retrySource == "hi")
        // 解析接口失败时直接变 failed，代次也加 1。
        session.fail(source: "hi", failure: .missingKey)
        #expect(session.state == .failed(source: "hi", failure: .missingKey) && session.generation == 2)
    }

    /// 取消：在途时作废请求、回到 idle，草稿与编辑窗口不变；旧代次的结果丢弃。不在途时收起编辑窗口。
    @Test func cancelAndStaleResults() {
        var session = ReplySession()
        session.begin(replyTo: "de")
        session.updateDraft("hi")
        let generation = session.start(source: "hi")
        #expect(session.cancel() == .abortRequest)
        #expect(session.state == .idle && session.isEditing && session.draft == "hi" && session.replyTo == "de")
        let stale = session.finish(generation: generation, outcome: .success(result()), autoCopy: true,
                                   returnToGame: true)
        #expect(stale == .stale && session.state == .idle)
        #expect(session.cancel() == .closeEditor)
        #expect(!session.isEditing && session.replyTo == nil && session.draft == "hi")
        #expect(session.cancel() == .none)
    }

    /// 失败后改了草稿再点「重试」：重发的是失败的那一句，成功后改过的草稿保留；草稿只多了首尾空白时照样清空。
    @Test func retryKeepsEditedDraft() {
        var session = ReplySession()
        session.begin(replyTo: nil)
        session.updateDraft("first")
        let first = session.start(source: "first")
        _ = session.finish(generation: first, outcome: .failure(.refused), autoCopy: false, returnToGame: false)
        session.updateDraft("second")
        let source = try? #require(session.retrySource)
        #expect(source == "first")
        let retried = session.start(source: "first")
        let retryResult = ReplyResult(source: "first", text: "RU:first", back: nil, target: "ru", spans: [])
        _ = session.finish(generation: retried, outcome: .success(retryResult), autoCopy: false, returnToGame: false)
        #expect(session.draft == "second")
        // 草稿就是提交的那句话（只差首尾空白）：成功后清空。
        session.updateDraft("  second \n")
        let again = session.start(source: "second")
        let againResult = ReplyResult(source: "second", text: "RU:second", back: nil, target: "ru", spans: [])
        _ = session.finish(generation: again, outcome: .success(againResult), autoCopy: false, returnToGame: false)
        #expect(session.draft.isEmpty)
    }

    /// 语言菜单选了一项：replyTo 清空，编辑窗口仍开着、草稿不变；replyTo 本来就没有时返回假。
    @Test func clearReplyToKeepsEditing() {
        var session = ReplySession()
        session.begin(replyTo: "ru")
        session.updateDraft("hi")
        let cleared = session.clearReplyTo()
        #expect(cleared && session.replyTo == nil && session.isEditing && session.draft == "hi")
        let clearedAgain = session.clearReplyTo()
        #expect(!clearedAgain)
    }

    /// 又提交了一次：第一次的结果是旧代次，丢弃；第二次的结果生效。
    @Test func resubmitDropsOlderGeneration() {
        var session = ReplySession()
        session.begin(replyTo: nil)
        let first = session.start(source: "a")
        session.fail(source: "a", failure: .notFound)
        let second = session.start(source: "a")
        #expect(session.finish(generation: first, outcome: .success(result()), autoCopy: false, returnToGame: false)
            == .stale)
        #expect(session.finish(generation: second, outcome: .failure(.refused), autoCopy: false, returnToGame: false)
            == .failed)
    }

    /// 失去焦点：编辑窗口收起，在途的请求继续，结果仍然生效（编辑窗口已关，不再要求关闭）。
    @Test func endEditingKeepsRequest() {
        var session = ReplySession()
        session.begin(replyTo: "ru")
        let generation = session.start(source: "hi")
        session.endEditing()
        #expect(!session.isEditing && session.replyTo == nil && session.state.isTranslating)
        let finish = session.finish(generation: generation, outcome: .success(result()), autoCopy: true,
                                    returnToGame: true)
        guard case .done(_, let closeEditor, _) = finish else {
            Issue.record("应成功")
            return
        }
        #expect(!closeEditor)
    }

    /// 点卡片：done 与 failed 时原文回到草稿并打开编辑；×：回到 idle，在途时作废；reset：全部收起。
    @Test func cardActionsAndReset() {
        var session = ReplySession()
        let generation = session.start(source: "hi")
        _ = session.finish(generation: generation, outcome: .success(result()), autoCopy: false, returnToGame: false)
        let opened = session.editResult()
        #expect(opened && session.draft == "hi" && session.isEditing)
        let dismissedIdle = session.dismiss()
        #expect(!dismissedIdle && session.state == .idle)
        let reopened = session.editResult()
        #expect(!reopened)
        let next = session.start(source: "hi")
        let dismissedInFlight = session.dismiss()
        #expect(dismissedInFlight && session.generation == next + 1)
        _ = session.start(source: "hi")
        let wasTranslating = session.reset()
        #expect(wasTranslating && session.state == .idle && !session.isEditing && session.draft == "hi")
    }

    /// 预填的条目存进译文缓存后，回显的那句话按源语言命中缓存。
    @Test func prefillHitsCache() {
        var cache = TranslationCache()
        let prefill = ReplyPrefill(original: "привет", translation: TranslatedText(text: "你好", sourceLanguage: "ru"))
        cache.store(prefill.translation, for: prefill.original, target: .zh)
        #expect(cache.value(for: "привет", target: .zh) == TranslatedText(text: "你好", sourceLanguage: "ru"))
        // 没有核对行：finish 给出的预填存的是原文，回显命中后显示用户自己写的那句话。
        var session = ReplySession()
        let generation = session.start(source: "去吉他")
        let noBack = ReplyResult(source: "去吉他", text: "go jita", back: nil, target: "en", spans: [])
        guard case .done(_, _, let stored) = session.finish(generation: generation, outcome: .success(noBack),
                                                            autoCopy: false, returnToGame: false) else {
            Issue.record("应成功")
            return
        }
        cache.store(stored.translation, for: stored.original, target: .zh)
        #expect(cache.value(for: "go jita", target: .zh) == TranslatedText(text: "去吉他", sourceLanguage: "en"))
    }

    /// 核对行的术语换回原文写法（5.7 节）：由答复建的结果里 back 已换过，卡片的核对行与缓存的预填都用换过的；
    /// 译文本身不换，只标色。对应 Windows 的 back_check_restores_terms。
    @Test func restoredBackFillsCardAndPrefill() {
        let terms = [ReplyTerm(source: "吉他", target: "Jita", style: .systemHigh),
                     ReplyTerm(source: "娜迦", target: "Naga", style: .ship)]
        let answer = ReplyAnswer(text: "dont go Jita, Naga on gate", back: "别走Jita，门口有Naga蹲门")
        let result = ReplyResult(source: "别走吉他，门口有娜迦蹲门", answer: answer, target: "en", terms: terms)
        #expect(result.back == "别走吉他，门口有娜迦蹲门")
        #expect(result.text == "dont go Jita, Naga on gate")
        #expect(result.spans.map(\.style) == [.translated, .systemHigh, .translated, .ship, .translated])
        // 状态机的预填与卡片都用换过的核对行。
        var session = ReplySession()
        let generation = session.start(source: result.source)
        let finish = session.finish(generation: generation, outcome: .success(result), autoCopy: false,
                                    returnToGame: false)
        let prefill = ReplyPrefill(original: "dont go Jita, Naga on gate",
                                   translation: TranslatedText(text: "别走吉他，门口有娜迦蹲门", sourceLanguage: "en"))
        #expect(finish == .done(copyText: nil, closeEditor: false, prefill: prefill))
        let bar = ReplyPresenter.bar(session: session, settings: ReplySettings(), target: "en",
                                     formatter: ReplyPresenterTests.Formatter())
        #expect(bar?.card == .result(spans: result.spans, back: "B:别走吉他，门口有娜迦蹲门", button: "C",
                                     isCopied: false))
        // 模型没给核对行时没有可换的，back 仍为 nil（预填存原文的情形见 prefillHitsCache）。
        let noBack = ReplyResult(source: "去吉他", answer: ReplyAnswer(text: "go Jita", back: nil), target: "en",
                                 terms: terms)
        #expect(noBack.back == nil)
    }
}

/// 输入条与卡片的内容。
struct ReplyPresenterTests {
    /// 测试用的界面文字（状态机的用例也借用）。
    struct Formatter: ReplyFormatting {
        func placeholder(language: String) -> String { "→\(language)" }
        var pending: String { "P" }
        var copy: String { "C" }
        var copied: String { "C✓" }
        var retry: String { "R" }
        func failed(_ failure: TranslationFailure) -> String { "F:\(failure)" }
        func backCheck(_ text: String) -> String { "B:\(text)" }
    }

    /// 关掉输入条且没有卡片、没在编辑时不画；打开时有占位文字与语言按钮。
    @Test func barVisibility() {
        var settings = ReplySettings()
        var session = ReplySession()
        let bar = ReplyPresenter.bar(session: session, settings: settings, target: "ru", formatter: Formatter())
        #expect(bar == OverlayReplyBar(placeholder: "→Русский", languageLabel: "→ RU", draft: "", isEditing: false,
                                       card: nil))
        settings.showBar = false
        #expect(ReplyPresenter.bar(session: session, settings: settings, target: "ru", formatter: Formatter()) == nil)
        session.begin(replyTo: nil)
        #expect(ReplyPresenter.bar(session: session, settings: settings, target: "ru", formatter: Formatter())?
            .isEditing == true)
    }

    /// 在途时输入条显示原文、卡片是「翻译中…」；结果卡片的核对行受开关控制；失败卡片带原因与重试。
    @Test func cards() {
        var settings = ReplySettings()
        var session = ReplySession()
        session.updateDraft("draft")
        let generation = session.start(source: "hi")
        let pending = ReplyPresenter.bar(session: session, settings: settings, target: "ru", formatter: Formatter())
        #expect(pending?.draft == "hi" && pending?.card == .pending("P"))
        let result = ReplyResult(source: "hi", text: "t", back: "b", target: "ru", spans: [OverlaySpan("t", .translated)])
        _ = session.finish(generation: generation, outcome: .success(result), autoCopy: true, returnToGame: true)
        let done = ReplyPresenter.bar(session: session, settings: settings, target: "ru", formatter: Formatter())
        #expect(done?.card == .result(spans: [OverlaySpan("t", .translated)], back: "B:b", button: "C✓", isCopied: true))
        settings.showBackCheck = false
        let noBack = ReplyPresenter.bar(session: session, settings: settings, target: "ru", formatter: Formatter())
        #expect(noBack?.card == .result(spans: [OverlaySpan("t", .translated)], back: nil, button: "C✓", isCopied: true))
        session.fail(source: "hi", failure: .notFound)
        let failed = ReplyPresenter.bar(session: session, settings: settings, target: "ru", formatter: Formatter())
        #expect(failed?.card == .failure(text: "F:notFound", button: "R"))
    }

    /// 语言菜单：「自动」一项写的是选了它之后会取到的语言，不看手动选的语言；手动选的语言规范化后打勾。
    @Test func languageChoice() {
        let choice = ReplyPresenter.languageChoice(source: "zh", override: "RU-ru", recent: ["de"])
        #expect(choice == ReplyLanguageChoice(automatic: "de", manual: "ru"))
        #expect(ReplyPresenter.languageChoice(source: "zh", override: nil, recent: []).manual == nil)
        // 「回复这一条…」记下的语言（replyTo）不进菜单：选中任何一项都会清掉它，「自动」写的是清掉之后的结果，
        // 打勾也仍在手动选的那一项上。replyTo 只影响语言按钮（见 languageMenuClearsReplyTo）。
        #expect(ReplyPresenter.languageChoice(source: "zh", override: nil, recent: []).automatic == "en")
        #expect(ReplyPresenter.languageChoice(source: "zh", override: "de", recent: ["ja"])
            == ReplyLanguageChoice(automatic: "ja", manual: "de"))
    }

    /// 语言按钮（对应 Windows 的 reply_language_rules）：「回复这一条…」记下的语言优先；在菜单里选了一项后
    /// replyTo 清掉，编辑仍开着，按钮立即换成菜单选的语言；之后再「回复这一条…」又换回那条消息的语言。
    @Test func languageMenuClearsReplyTo() {
        var session = ReplySession()
        let settings = ReplySettings()
        session.begin(replyTo: "ru")
        func label(override: String?) -> String? {
            let target = ReplyTargetRules.resolve(source: "zh", replyTo: session.replyTo, override: override,
                                                  recent: [])
            return ReplyPresenter.bar(session: session, settings: settings, target: target,
                                      formatter: Formatter())?.languageLabel
        }
        #expect(label(override: "de") == "→ RU")
        session.clearReplyTo()
        #expect(session.isEditing && label(override: "de") == "→ DE")
        // 再「回复这一条…」又换回那条消息的语言；选了「自动」也一样清掉，自动没有可用的最近语言时是英文。
        session.begin(replyTo: "ru")
        #expect(label(override: nil) == "→ RU")
        session.clearReplyTo()
        #expect(label(override: nil) == "→ EN")
    }
}
