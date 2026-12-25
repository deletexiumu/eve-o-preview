// SPDX-License-Identifier: GPL-3.0-or-later
//
// 协调器的输入法候选框跟随部分（docs/design-ime-follow.md 第 5 节）：把开关、权限、前台、客户端与屏幕
// 汇成一个状态交给平台层。同样的状态重复交过去没有副作用，所以这里不去重，任何一项变了都可以调用。

import Foundation
import EVEOPreviewCore

extension AppCoordinator {
    /// 按当前状态启动、更新或停用候选框跟随。
    ///
    /// 由 `refreshFrontmost()`（每次轮询与前台变化都会经过）、配置、权限与屏幕变化、回复编辑窗口的开合调用。
    /// 开关关掉、没有辅助功能权限或正在退出时停用；没有权限时不另外提示。
    func updateImeFollow() {
        imeFollowSawReplyEditing = chat.translation.isReplyEditing
        guard !isStopped, config.config.general.imeFollow, permissions.accessibility else {
            services.imeFollower.update(nil)
            return
        }
        var frontmostWindow: WindowID?
        // 回复编辑窗口是非激活面板：在里面打字时前台仍是客户端，但输入法拿得到正确的位置，不应移动。
        if case .client(let pid) = frontmost, !chat.translation.isReplyEditing {
            frontmostWindow = registry.client(withPID: pid)?.id
        }
        let clients = Dictionary(registry.clients.map { ($0.id, $0.pid) }, uniquingKeysWith: { first, _ in first })
        services.imeFollower.update(ImeFollowContext(clients: clients, frontmost: frontmostWindow, screens: screens))
    }

    /// 回复编辑窗口可能刚打开或收起：键盘输入的去向变了才更新。草稿每改一个字都会调用，所以先比较。
    func replyEditingMayHaveChanged() {
        guard chat.translation.isReplyEditing != imeFollowSawReplyEditing else { return }
        updateImeFollow()
    }
}
