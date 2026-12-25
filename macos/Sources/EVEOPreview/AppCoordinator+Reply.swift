// SPDX-License-Identifier: GPL-3.0-or-later
//
// 协调器的回复翻译部分（docs/design-reply-translation.md 7.3～7.5 节）：
// - InfoOverlayDelegate 里回复翻译的三个方法：输入条、卡片与编辑窗口的动作交给翻译控制器；语言按钮弹语言菜单；
//   右键菜单「显示输入条」的勾选状态。
// - replyInputHotkey()：热键「打开回复输入」。翻译浮窗可见时，没在编辑就打开，正在编辑就取消；不可见时不做任何事。
// - startReplyTranslation()：在 startChatOverlays() 里调用，把语言菜单的选择写进配置（reply.targets[频道键]）。
// 回复翻译的规则都在翻译控制器与 Core 里，这里只转发与改配置。

import AppKit
import EVEOPreviewCore

extension AppCoordinator {
    /// 接上翻译控制器的回调：语言菜单选了回复语言时写进当前配置方案；nil 表示「自动」，删掉这一项。
    func startReplyTranslation() {
        chat.translation.onReplyTargetSelected = { [weak self] channelKey, code in
            self?.config.updateActiveProfile { $0.translation.reply.targets[channelKey] = code }
        }
    }

    /// 热键「打开回复输入」（7.5 节）：翻译浮窗可见时，没在编辑就打开，正在编辑就取消；不可见时不做任何事。
    func replyInputHotkey() {
        guard !isStopped, overlayManager.visibleKinds().contains(.translation) else { return }
        let translation = chat.translation
        if translation.isReplyEditing {
            translation.cancelReply()
        } else {
            translation.beginReply(lineID: nil)
        }
        updateImeFollow()
    }

    /// 回复输入条、卡片或编辑窗口的动作：交给翻译控制器（6.2 节的接口）。预警浮窗没有这些动作。
    func overlayReplyAction(_ action: OverlayReplyAction, for kind: OverlayKind) {
        guard kind == .translation, !isStopped else { return }
        let translation = chat.translation
        switch action {
        case .begin: translation.beginReply(lineID: nil)
        case .draftChanged(let text): translation.replyDraftChanged(text)
        case .submit: translation.submitReply()
        case .cancel: translation.cancelReply()
        case .endEditing: translation.endReplyEditing()
        case .copy: translation.copyReply()
        case .edit: translation.editReplyResult()
        case .retry: translation.retryReply()
        case .dismiss: translation.dismissReply()
        }
        // 编辑窗口打开或收起，键盘输入的去向变了。
        updateImeFollow()
    }

    /// 点了回复输入条的语言按钮：在按钮下方弹语言菜单（7.4 节），选中后写进配置。
    func overlayReplyLanguageClicked(for kind: OverlayKind) {
        guard kind == .translation, !isStopped else { return }
        let translation = chat.translation
        let menu = ReplyLanguageMenu.make(translation.replyLanguageChoice()) { [weak translation] code in
            translation?.setReplyTarget(code)
        }
        overlayManager.showReplyLanguageMenu(menu, for: .translation)
    }

    /// 右键菜单「显示输入条」的勾选状态；预警浮窗没有回复输入，返回 nil。
    func overlayShowsReplyBar(_ kind: OverlayKind) -> Bool? {
        kind == .translation ? profile.translation.reply.showBar : nil
    }
}
