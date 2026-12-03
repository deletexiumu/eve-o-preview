// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的值类型（docs/design-reply-translation.md 4.3 节、5.4 节、6.1 节），对应 Windows 的 translation/reply/mod.rs。
// 用户在翻译浮窗底部写自己的语言，应用译成对方的语言放进剪贴板。Core 里只有纯函数与值类型：
// - ReplyTargetRules：回复语言的代码、显示名、语言按钮的文字、频道键与自动取语言的规则。
// - ReplyPrompt：系统提示、用户消息与答复的解析。
// - ReplyTerms：候选术语与译文的标色。
// - ReplySession：状态机（状态、草稿、编辑窗口、代次），控制器只执行它给出的动作。
// - 这里：答复（ReplyAnswer）、候选术语（ReplyTerm）、结果（ReplyResult）与状态（ReplyState）。
//
// 回复语言用小写的语言代码（String）表示，不限于界面支持的 8 种：模型报告的原文语言可以是任何语言。
// 源语言（用户写的语言）是翻译设置里的目标语言，传进来的是 AppLanguage 的原始值。

import Foundation

/// 模型的答复解析后的结果（4.3 节）。
public struct ReplyAnswer: Sendable, Equatable {
    /// 译文，一行，非空。
    public var text: String
    /// 把译文直译回源语言的核对行；模型没给或为空时为 nil。
    public var back: String?

    /// 用译文与核对行建一个答复。
    public init(text: String, back: String?) {
        self.text = text
        self.back = back
    }
}

/// 一个候选术语（5.4 节）：原文里的写法 → 译文里应使用的写法，另带标色用的样式。
public struct ReplyTerm: Sendable, Equatable {
    /// 原文里的写法（官方名已去掉末尾的 `*`）。
    public var source: String
    /// 译文里应使用的写法。
    public var target: String
    /// 在译文里命中时的样式：舰船、按安全等级的星系、情报用语或行话。
    public var style: OverlaySpanStyle

    /// 用两种写法与样式建一项。
    public init(source: String, target: String, style: OverlaySpanStyle) {
        self.source = source
        self.target = target
        self.style = style
    }
}

/// 一次成功的回复翻译（6.1 节）。
public struct ReplyResult: Sendable, Equatable {
    /// 用户写的原文（提交时去掉首尾空白后的文字）。
    public var source: String
    /// 译文。
    public var text: String
    /// 核对行（不带「核对：」前缀，术语已换回原文写法）；没有时为 nil。
    public var back: String?
    /// 回复语言的代码。
    public var target: String
    /// 译文按候选术语分段后的样式（`ReplyTerms.highlight`）。
    public var spans: [OverlaySpan]
    /// 已放进剪贴板。
    public var isCopied: Bool

    /// 用各字段建一个结果。
    public init(source: String, text: String, back: String?, target: String, spans: [OverlaySpan],
                isCopied: Bool = false) {
        self.source = source
        self.text = text
        self.back = back
        self.target = target
        self.spans = spans
        self.isCopied = isCopied
    }
}

extension ReplyResult {
    /// 由模型的答复建结果（6.2 节）：译文按候选术语标色；核对行先经 `ReplyTerms.restore` 把术语换回原文写法
    /// （5.7 节），结果卡片的核对行与译文缓存的预填（ReplySession.finish）用的都是换过的。
    public init(source: String, answer: ReplyAnswer, target: String, terms: [ReplyTerm]) {
        self.init(source: source, text: answer.text,
                  back: answer.back.map { ReplyTerms.restore(text: $0, terms: terms) }, target: target,
                  spans: ReplyTerms.highlight(text: answer.text, terms: terms))
    }
}

/// 回复翻译的状态（6.1 节）。草稿（draft）与编辑窗口是否开着（isEditing）与状态无关，由 ReplySession 另存。
public enum ReplyState: Sendable, Equatable {
    /// 没有卡片。
    case idle
    /// 请求在途，关联值是送去翻译的原文。
    case translating(source: String)
    /// 有结果。
    case done(ReplyResult)
    /// 失败，原文保留，可以重试或改了再提交；失败的分类同正向翻译。
    case failed(source: String, failure: TranslationFailure)

    /// 状态里的原文：translating、done、failed 有，idle 没有。
    public var source: String? {
        switch self {
        case .idle: return nil
        case .translating(let source), .failed(let source, _): return source
        case .done(let result): return result.source
        }
    }

    /// 是否没有卡片。
    public var isIdle: Bool {
        if case .idle = self { return true }
        return false
    }

    /// 是否有请求在途。
    public var isTranslating: Bool {
        if case .translating = self { return true }
        return false
    }
}
