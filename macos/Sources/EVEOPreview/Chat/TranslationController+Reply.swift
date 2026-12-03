// SPDX-License-Identifier: GPL-3.0-or-later
//
// 翻译控制器的回复翻译部分（docs/design-reply-translation.md 6.2 节）。界面只调本文件的接口；状态的变化全部由
// Core 的 ReplySession 决定，这里执行它给出的动作：发请求、取消请求、放进剪贴板、预填译文缓存、写日志。
//
// 规则：
// - 请求不进翻译队列，单独发送，同一时刻至多一条在途（R4）。用「翻译」页配置的服务与 Key；内存里没有 Key 时
//   允许不弹窗地读一次钥匙串。解析接口或 Key 失败时卡片直接显示失败。
// - 每次提交加一个代次（ReplySession.generation）；旧代次的结果丢弃。翻译功能被关掉、控制器停止时取消在途的请求
//   并回到 idle（resetReply，由 update(context:) 与 stop() 调用）。
// - 成功：按 ReplySession 的要求复制、预填缓存（目标语言是源语言，原文语言是回复语言）；失败不改翻译队列。
// - 编辑窗口的收起与焦点：isEditing 变假后，浮窗按内容收起编辑窗口（orderOut），键盘焦点自动回到游戏。
// - 日志只写「发送，候选术语 N 个」「收到，耗时 X 毫秒」与失败的种类，不写原文、译文与语言。

import AppKit
import EVEOPreviewCore

extension TranslationController {
    // MARK: - 界面调用的接口（6.2 节）

    /// 打开回复输入。lineID 是右键「回复这一条…」的那一行，它的原文语言成为 replyTo；已有的卡片保留。
    func beginReply(lineID: UInt64?) {
        guard isEnabled else { return }
        replySession.begin(replyTo: lineID.flatMap(sourceLanguage(ofLine:)))
        onChange?()
    }

    /// 编辑窗口里的文字变了。
    func replyDraftChanged(_ text: String) {
        guard replySession.draft != text else { return }
        replySession.updateDraft(text)
        onChange?()
    }

    /// Enter：草稿去首尾空白后不为空、且没有请求在途时提交。
    func submitReply() {
        guard isEnabled, let source = replySession.submittableSource else { return }
        sendReply(source)
    }

    /// Esc 或热键：在途时取消请求并回到编辑；否则收起编辑窗口（焦点回到游戏）。
    func cancelReply() {
        if replySession.cancel() == .abortRequest {
            replyTask?.cancel()
            replyTask = nil
        }
        onChange?()
    }

    /// 编辑窗口失去焦点或浮窗被隐藏：收起编辑窗口，在途的请求继续。
    func endReplyEditing() {
        guard replySession.isEditing || replySession.replyTo != nil else { return }
        replySession.endEditing()
        onChange?()
    }

    /// 卡片的「复制」：把译文放进剪贴板，按钮换成「已复制 ✓」。
    func copyReply() {
        guard let text = replySession.copy() else { return }
        writeClipboard(text)
        onChange?()
    }

    /// 点卡片的文字：原文回到草稿，打开编辑。
    func editReplyResult() {
        guard isEnabled, replySession.editResult() else { return }
        onChange?()
    }

    /// 失败卡片的「重试」：用同一句原文重新提交。
    func retryReply() {
        guard isEnabled, let source = replySession.retrySource else { return }
        sendReply(source)
    }

    /// 卡片的「×」：卡片消失；请求在途时取消它。
    func dismissReply() {
        if replySession.dismiss() {
            replyTask?.cancel()
            replyTask = nil
        }
        onChange?()
    }

    /// 语言菜单选了一项：写 `reply.targets[频道键]`；nil 表示「自动」，删掉这一项。由协调器写进配置。
    /// 同时清掉「回复这一条…」记下的语言（编辑窗口仍开着）：这次回复按菜单的选择走，语言按钮立即换成它。
    func setReplyTarget(_ code: String?) {
        let cleared = replySession.clearReplyTo()
        onReplyTargetSelected?(ReplyTargetRules.channelKey(channels: settings.channels), code)
        // 写配置会经 update(context:) 刷新；replyTo 变了时这里再刷新一次，不依赖配置是否真的变了（如重选同一项）。
        if cleared { onChange?() }
    }

    /// 语言菜单的内容：自动取到的语言与手动选的语言（7.4 节）。
    func replyLanguageChoice() -> ReplyLanguageChoice {
        ReplyPresenter.languageChoice(source: replySourceCode, replyTo: replySession.replyTo,
                                      override: replyOverride, recent: recentReplyLanguages())
    }

    /// 编辑窗口是否开着（热键据此决定打开还是取消）。
    var isReplyEditing: Bool { replySession.isEditing }

    // MARK: - 内容

    /// 翻译浮窗底部的输入条；功能没开或不用显示时为 nil。
    func replyBar() -> OverlayReplyBar? {
        guard isEnabled else { return nil }
        return ReplyPresenter.bar(session: replySession, settings: settings.reply, target: currentReplyTarget(),
                                  formatter: ReplyFormatter(strings: L10n.translation))
    }

    /// 翻译功能被关掉或控制器停止：取消在途的回复请求，回到 idle，收起编辑窗口。
    func resetReply() {
        replySession.reset()
        replyTask?.cancel()
        replyTask = nil
    }

    // MARK: - 发送与结果

    /// 源语言的代码：翻译设置里的目标语言（用户写的语言）。
    private var replySourceCode: String {
        (target ?? settings.targetLanguage.resolved(ui: L10n.language)).rawValue
    }

    /// 当前翻译频道的手动回复语言（原值，未规范化）；没有时为 nil。
    private var replyOverride: String? {
        settings.reply.targets[ReplyTargetRules.channelKey(channels: settings.channels)]
    }

    /// 现在提交会用的回复语言（3.2 节）。
    private func currentReplyTarget() -> String {
        ReplyTargetRules.resolve(source: replySourceCode, replyTo: replySession.replyTo, override: replyOverride,
                                 recent: recentReplyLanguages())
    }

    /// 活动角色在翻译缓冲里阶段是 done 的消息的原文语言代码，旧的在前。
    private func recentReplyLanguages() -> [String] {
        guard let active = context?.activeCharacter else { return [] }
        return queue.items(for: active).compactMap { item in
            if case .done(_, let language) = item.phase { return language }
            return nil
        }
    }

    /// 某一行（活动角色的缓冲里）的原文语言；不是 done 或找不到时为 nil。
    private func sourceLanguage(ofLine id: UInt64) -> String? {
        guard let active = context?.activeCharacter,
              let item = queue.items(for: active).first(where: { $0.id == id }),
              case .done(_, let language) = item.phase else { return nil }
        return language
    }

    /// 解析接口与 Key，算回复语言与候选术语，发请求。解析失败时卡片直接显示失败。
    private func sendReply(_ source: String) {
        guard let context else { return }
        let endpoint: TranslationEndpoint
        switch TranslationProviders.resolve(context.general.translationEndpoint) {
        case .failure(let issue):
            failReply(source, .notConfigured(issue))
            return
        case .success(let resolved):
            endpoint = resolved
        }
        // 内存里没有这个预设的 Key 时允许读一次钥匙串，不弹窗（6.2 节）。
        if Self.usesKey(endpoint.provider), keyProvider != endpoint.provider || !isKeyValue {
            loadKey(for: endpoint.provider, interactive: false)
            // 这次读到了 Key，而正向翻译正因为没有 Key 暂停着：解除暂停（与「测试」按钮相同的做法）。
            if isKeyValue, queue.status == .blocked(.missingKey) || queue.status == .blocked(.keychainUnavailable) {
                restart()
            }
        }
        var apiKey: String?
        if case .value(let value) = key, keyProvider == endpoint.provider { apiKey = value }
        if endpoint.requiresKey && apiKey == nil {
            failReply(source, key == .unavailable ? .keychainUnavailable : .missingKey)
            return
        }
        let sourceCode = replySourceCode
        let replyTarget = currentReplyTarget()
        let terms = ReplyTerms.candidates(text: ReplyPrompt.sourceText(source), data: context.staticData,
                                          glossary: .shared, target: replyTarget)
        let content = ReplyPrompt.content(text: source, terms: terms, source: sourceCode, target: replyTarget,
                                          backCheck: settings.reply.showBackCheck)
        let request = TranslationWire.request(endpoint: endpoint, apiKey: apiKey, content: content)
        let transport = services.translationTransport
        let kind = endpoint.kind
        let sent = ReplySent(source: source, sourceCode: sourceCode, target: replyTarget, terms: terms, kind: kind,
                             generation: replySession.start(source: source), started: Date())
        log.info("回复翻译：发送，候选术语 \(terms.count) 个")
        replyTask?.cancel()
        replyTask = Task { [weak self] in
            let result = await transport.send(request)
            self?.finishReply(result, sent: sent)
        }
        onChange?()
    }

    /// 发不出去：卡片显示失败，日志只写失败的种类。
    private func failReply(_ source: String, _ failure: TranslationFailure) {
        replySession.fail(source: source, failure: failure)
        log.notice("回复翻译失败：\(Self.logName(failure), privacy: .public)")
        onChange?()
    }

    /// 一次回复请求的结果：交给状态机，再按它的要求复制、预填缓存。
    private func finishReply(_ result: Result<TranslationHTTPResponse, TranslationTransportError>, sent: ReplySent) {
        if sent.generation == replySession.generation { replyTask = nil }
        guard !isStopped else { return }
        let milliseconds = Int(Date().timeIntervalSince(sent.started) * 1_000)
        let outcome = Self.replyOutcome(result, kind: sent.kind).map { answer in
            ReplyResult(source: sent.source, text: answer.text, back: answer.back, target: sent.target,
                        spans: ReplyTerms.highlight(text: answer.text, terms: sent.terms))
        }
        let reply = settings.reply
        switch replySession.finish(generation: sent.generation, outcome: outcome, autoCopy: reply.autoCopy,
                                   returnToGame: reply.returnToGame) {
        case .stale:
            return
        case .done(let copyText, _, let prefill):
            if let copyText { writeClipboard(copyText) }
            // 用户在游戏里发出这句话后，日志里的回显直接命中缓存，不再请求。
            // 没有核对行时 prefill 存的是原文（ReplySession.finish 决定）。
            if let language = AppLanguage(rawValue: sent.sourceCode) {
                cache.store(prefill.translation, for: prefill.original, target: language)
                scheduleCacheSave()
            }
            log.info("回复翻译：收到，耗时 \(milliseconds) 毫秒")
        case .failed:
            if case .failure(let failure) = outcome {
                log.notice("回复翻译失败：\(Self.logName(failure), privacy: .public)，耗时 \(milliseconds) 毫秒")
            }
        }
        onChange?()
    }

    /// 答复换成译文与核对行，或失败。失败的分类与正向翻译相同。
    private static func replyOutcome(_ result: Result<TranslationHTTPResponse, TranslationTransportError>,
                                     kind: TranslationAPIKind) -> Result<ReplyAnswer, TranslationFailure> {
        switch result {
        case .failure(let error):
            return .failure(TranslationWire.failure(for: error))
        case .success(let response):
            do {
                return .success(try ReplyPrompt.parse(try TranslationWire.answer(from: response, kind: kind)))
            } catch {
                return .failure(error)
            }
        }
    }

    /// 把文字放进系统剪贴板。
    static func writeSystemClipboard(_ text: String) {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
    }
}

/// 一次回复请求发出时的上下文，结果回来时用。
private struct ReplySent: Sendable {
    /// 用户写的原文（去掉首尾空白）。
    var source: String
    /// 源语言的代码（预填缓存时的目标语言）。
    var sourceCode: String
    /// 回复语言的代码。
    var target: String
    /// 候选术语，给译文标色用。
    var terms: [ReplyTerm]
    /// 接口种类，取答复的文字用。
    var kind: TranslationAPIKind
    /// 这次请求的代次。
    var generation: Int
    /// 发出的时刻。
    var started: Date
}

/// 回复输入条的界面文字：用 L10n.translation 实现 Core 的 ReplyFormatting。
struct ReplyFormatter: ReplyFormatting {
    /// 翻译域的文字。
    let strings: any TranslationStrings

    func placeholder(language: String) -> String { strings.replyPlaceholder(language) }
    var pending: String { strings.replyPending }
    var copy: String { strings.replyCopy }
    var copied: String { strings.replyCopied }
    var retry: String { strings.replyRetry }
    func failed(_ failure: TranslationFailure) -> String { strings.replyFailed(strings.failureText(failure)) }
    func backCheck(_ text: String) -> String { strings.replyBackCheck(text) }
}
