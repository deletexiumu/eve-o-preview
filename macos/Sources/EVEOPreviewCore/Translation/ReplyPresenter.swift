// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复输入条与结果卡片的内容（docs/design-reply-translation.md 7.1 节）：由状态机、设置与回复语言拼出
// OverlayReplyBar，浮窗面板只按字段画。界面文字由 App 的格式器给出（界面语言），Core 不含界面文字。
// - 有输入条的条件：reply.showBar 为真、或正在编辑、或状态不是 idle。
// - draft：translating 时是送去翻译的原文，其余状态是草稿。
// - 卡片：translating 是「翻译中…」；done 是分段的译文、核对行（showBackCheck 为假或没有 back 时不显示）与
//   「复制」或「已复制 ✓」；failed 是「没译出来：<原因>」与「重试」；idle 没有卡片。
// - 语言菜单（7.4 节）：「自动」一项显示自动规则取到的语言；手动选了语言时那一项打勾，否则「自动」打勾。

import Foundation

/// 回复输入条用到的界面文字。
public protocol ReplyFormatting: Sendable {
    /// 输入条的占位文字，参数是回复语言的名称（`ReplyTargetRules.displayName`）。
    func placeholder(language: String) -> String
    /// 「翻译中…」。
    var pending: String { get }
    /// 「复制」。
    var copy: String { get }
    /// 「已复制 ✓」。
    var copied: String { get }
    /// 「重试」。
    var retry: String { get }
    /// 「没译出来：<原因>」。
    func failed(_ failure: TranslationFailure) -> String
    /// 「核对：<text>」。
    func backCheck(_ text: String) -> String
}

/// 语言菜单的内容（7.4 节）。
public struct ReplyLanguageChoice: Sendable, Equatable {
    /// 选了「自动」之后会取到的语言代码（不看手动选的语言，也不看 replyTo）。
    public var automatic: String
    /// 手动选的语言代码（规范化后）；没有时为 nil，「自动」一项打勾。
    public var manual: String?

    /// 用两个代码建菜单的内容。
    public init(automatic: String, manual: String?) {
        self.automatic = automatic
        self.manual = manual
    }
}

/// 回复输入条的内容。
public enum ReplyPresenter {
    /// 输入条；不用显示时为 nil。`target` 是当前取到的回复语言代码。
    public static func bar(session: ReplySession, settings: ReplySettings, target: String,
                           formatter: any ReplyFormatting) -> OverlayReplyBar? {
        guard settings.showBar || session.isEditing || !session.state.isIdle else { return nil }
        let draft: String
        if case .translating(let source) = session.state { draft = source } else { draft = session.draft }
        return OverlayReplyBar(placeholder: formatter.placeholder(language: ReplyTargetRules.displayName(target)),
                               languageLabel: ReplyTargetRules.chipLabel(target), draft: draft,
                               isEditing: session.isEditing,
                               card: card(session.state, showBackCheck: settings.showBackCheck, formatter: formatter))
    }

    /// 结果卡片；idle 时没有。
    static func card(_ state: ReplyState, showBackCheck: Bool, formatter: any ReplyFormatting) -> OverlayReplyCard? {
        switch state {
        case .idle:
            return nil
        case .translating:
            return .pending(formatter.pending)
        case .done(let result):
            let back = showBackCheck ? result.back.map { formatter.backCheck($0) } : nil
            return .result(spans: result.spans, back: back, button: result.isCopied ? formatter.copied : formatter.copy,
                           isCopied: result.isCopied)
        case .failed(_, let failure):
            return .failure(text: formatter.failed(failure), button: formatter.retry)
        }
    }

    /// 语言菜单的内容：自动取到的语言与手动选的语言（7.4 节）。`override` 是 `reply.targets[频道键]` 的原值。
    /// 「自动」一项写的是选了它之后会取到的语言：不看手动选择，也不看「回复这一条…」记下的语言
    /// （选中菜单的任何一项都会清掉它），所以这里不收 replyTo。
    public static func languageChoice(source: String, override: String?, recent: [String]) -> ReplyLanguageChoice {
        ReplyLanguageChoice(automatic: ReplyTargetRules.resolve(source: source, replyTo: nil, override: nil,
                                                                recent: recent),
                            manual: ReplyTargetRules.normalize(override))
    }
}
