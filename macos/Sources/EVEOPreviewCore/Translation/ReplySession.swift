// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的状态机（docs/design-reply-translation.md 6.1 节、6.2 节）。值类型，只改状态、草稿、编辑窗口与代次，
// 不发请求、不碰剪贴板与缓存：这些副作用由各方法的返回值告诉调用方（macOS 的 TranslationController+Reply.swift），
// 调用方照做。这样控制器的规则都能在 Core 里单元测试。
//
// 规则：
// - begin：记下 replyTo，isEditing 为真。已有 done 或 failed 的卡片保留，直到提交。
// - submittableSource：草稿去首尾空白后为空、或已有请求在途时为 nil；否则是要送去翻译的原文。
// - start：代次加 1，状态变 translating；fail：代次加 1，状态直接变 failed（接口或 Key 解析失败时）。
// - cancel：translating 时代次加 1（在途的结果作废）、状态回到 idle，草稿与 isEditing 不变；
//   否则关掉编辑窗口并清空 replyTo。
// - endEditing：编辑窗口失去焦点或浮窗被隐藏，isEditing 为假、replyTo 清空；在途的请求继续。
// - clearReplyTo：语言菜单选了一项（包括「自动」），replyTo 清空，编辑窗口不变；这次回复按菜单的选择走。
// - finish：代次不是当前的、或已不在 translating 时丢弃。成功时状态变 done；autoCopy 为真时标 isCopied 并要求
//   复制；草稿去首尾空白后等于这次请求的原文时清空（失败后改过草稿又点「重试」时保留改过的草稿），replyTo 清空；
//   autoCopy 与 returnToGame 都为真时关掉编辑窗口（把焦点还给游戏）；总是要求预填译文缓存：有 back 时存
//   「译文 → back」，没有 back（关了核对行或模型没给）时存「译文 → 这次请求的原文」。
//   失败时状态变 failed，isEditing 与剪贴板都不动。
// - dismiss：状态变 idle；有请求在途时代次加 1，在途的结果作废。
// - reset：翻译功能被关掉或控制器停止，取消在途的请求、回到 idle 并关掉编辑窗口；草稿保留。

import Foundation

/// 成功的回复要预填进译文缓存的一条（6.2 节）：用户发出这句话后，日志里的回显直接命中缓存，不再请求。
public struct ReplyPrefill: Sendable, Equatable {
    /// 缓存键的原文：回复的译文（游戏里会出现的那句话）。
    public var original: String
    /// 存进缓存的「译文」：模型给的核对行，即译回源语言的意思；没有核对行时是这次请求的原文。
    public var translation: TranslatedText

    /// 用原文与译文建一条。
    public init(original: String, translation: TranslatedText) {
        self.original = original
        self.translation = translation
    }
}

/// 一次请求的结果交给状态机后，调用方要做的事。
public enum ReplyFinish: Sendable, Equatable {
    /// 旧代次或已取消的结果，丢弃，什么都不做。
    case stale
    /// 成功。copyText 有值时放进剪贴板；closeEditor 为真时收起编辑窗口并把焦点还给游戏；
    /// prefill 总要存进译文缓存（目标语言是源语言）。
    case done(copyText: String?, closeEditor: Bool, prefill: ReplyPrefill)
    /// 失败，状态已变 failed；剪贴板与编辑窗口都不动。
    case failed
}

/// `cancel()` 之后调用方要做的事。
public enum ReplyCancel: Sendable, Equatable {
    /// 没有可取消的。
    case none
    /// 取消在途的请求，编辑窗口仍开着。
    case abortRequest
    /// 收起编辑窗口并把焦点还给游戏。
    case closeEditor
}

/// 回复翻译的状态机。
public struct ReplySession: Sendable, Equatable {
    /// 状态。
    public private(set) var state: ReplyState = .idle
    /// 编辑窗口里的文字：取消编辑时保留；译成功且草稿仍是提交的那句话时清空。
    public private(set) var draft = ""
    /// 编辑窗口是否开着。
    public private(set) var isEditing = false
    /// 「回复这一条…」选中的那条消息的原文语言；没有时为 nil。
    public private(set) var replyTo: String?
    /// 请求的代次：每次提交、取消或作废都加 1，旧代次的结果丢弃。
    public private(set) var generation = 0

    /// 建一个空的状态机：没有卡片，编辑窗口关着。
    public init() {}

    /// 打开编辑（beginReply）：记下 replyTo，编辑窗口打开。已有的卡片保留。
    public mutating func begin(replyTo code: String?) {
        replyTo = code
        isEditing = true
    }

    /// 编辑窗口里的文字变了（replyDraftChanged）。
    public mutating func updateDraft(_ text: String) {
        draft = text
    }

    /// 要提交的原文：草稿去首尾空白后的文字。为空、或已有请求在途时为 nil（不做任何事）。
    public var submittableSource: String? {
        guard !state.isTranslating else { return nil }
        let source = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        return source.isEmpty ? nil : source
    }

    /// 重试用的原文：只有 failed 时有值。
    public var retrySource: String? {
        if case .failed(let source, _) = state { return source }
        return nil
    }

    /// 请求发出：代次加 1，状态变 translating，返回这次请求的代次。
    public mutating func start(source: String) -> Int {
        generation += 1
        state = .translating(source: source)
        return generation
    }

    /// 发不出去（接口设置或 Key 有问题）：代次加 1，状态直接变 failed。
    public mutating func fail(source: String, failure: TranslationFailure) {
        generation += 1
        state = .failed(source: source, failure: failure)
    }

    /// 取消（Esc 或热键）：translating 时作废在途的请求、回到 idle，草稿与编辑窗口不变；否则收起编辑窗口。
    public mutating func cancel() -> ReplyCancel {
        if state.isTranslating {
            generation += 1
            state = .idle
            return .abortRequest
        }
        let wasEditing = isEditing
        isEditing = false
        replyTo = nil
        return wasEditing ? .closeEditor : .none
    }

    /// 编辑窗口失去焦点或浮窗被隐藏：编辑窗口收起，replyTo 清空；在途的请求继续。
    public mutating func endEditing() {
        isEditing = false
        replyTo = nil
    }

    /// 语言菜单选了一项（包括「自动」）：清空 replyTo，编辑窗口不变，语言按钮立即换成菜单选的结果。
    /// 返回 replyTo 原来是否有值（没有时调用方不必刷新界面）。
    @discardableResult
    public mutating func clearReplyTo() -> Bool {
        guard replyTo != nil else { return false }
        replyTo = nil
        return true
    }

    /// 点「复制」：done 时标 isCopied，返回要放进剪贴板的译文；其他状态返回 nil。
    public mutating func copy() -> String? {
        guard case .done(var result) = state else { return nil }
        result.isCopied = true
        state = .done(result)
        return result.text
    }

    /// 点卡片的文字：done 或 failed 时把原文放回草稿并打开编辑窗口，返回是否打开了。
    @discardableResult
    public mutating func editResult() -> Bool {
        switch state {
        case .done(let result): draft = result.source
        case .failed(let source, _): draft = source
        case .idle, .translating: return false
        }
        isEditing = true
        return true
    }

    /// 点卡片的「×」：状态变 idle。有请求在途时作废它，返回真，调用方取消请求。
    @discardableResult
    public mutating func dismiss() -> Bool {
        let wasTranslating = state.isTranslating
        if wasTranslating { generation += 1 }
        state = .idle
        return wasTranslating
    }

    /// 翻译功能被关掉或控制器停止：作废在途的请求，回到 idle，收起编辑窗口。返回是否有请求在途。
    @discardableResult
    public mutating func reset() -> Bool {
        let wasTranslating = state.isTranslating
        generation += 1
        state = .idle
        isEditing = false
        replyTo = nil
        return wasTranslating
    }

    /// 一次请求的结果。`outcome` 成功时是控制器拼好的结果（spans 已标色，isCopied 由这里决定）。
    public mutating func finish(generation sent: Int, outcome: Result<ReplyResult, TranslationFailure>,
                                autoCopy: Bool, returnToGame: Bool) -> ReplyFinish {
        // 旧代次的结果（已取消、已作废或又提交了一次）丢弃。
        guard sent == generation, case .translating(let source) = state else { return .stale }
        switch outcome {
        case .success(var result):
            result.isCopied = autoCopy
            state = .done(result)
            // 草稿还是提交的那句话时清空；失败后改了草稿又点「重试」（重发的是失败的那一句）时，改过的草稿保留。
            if draft.trimmingCharacters(in: .whitespacesAndNewlines) == source { draft = "" }
            replyTo = nil
            // 两个开关都开时，复制后关掉编辑窗口，键盘回到游戏，用户直接粘贴。
            let closeEditor = autoCopy && returnToGame && isEditing
            if autoCopy && returnToGame { isEditing = false }
            // 目标语言是源语言、原文语言是回复语言：回显的那句话会被当成「回复语言写的，译成源语言是 back」。
            // 没有 back 时存这次请求的原文：回显的本来就是用户自己写的这句话，同样不必再请求。
            let prefill = ReplyPrefill(original: result.text,
                                       translation: TranslatedText(text: result.back ?? source,
                                                                   sourceLanguage: result.target))
            return .done(copyText: autoCopy ? result.text : nil, closeEditor: closeEditor, prefill: prefill)
        case .failure(let failure):
            state = .failed(source: source, failure: failure)
            return .failed
        }
    }
}
