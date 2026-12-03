// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复输入条的语言菜单（docs/design-reply-translation.md 7.4 节），与频道切换菜单同款的原生菜单：
// - 第一项「自动（<当前自动取到的语言名>）」，分隔线；
// - 然后是 English、Русский、简体中文、日本語、한국어、Français、Deutsch、Español（ReplyTargetRules.menuLanguages）；
// - 手动选的语言不在这 8 种里时（如手改配置写了 pt），在末尾补一项并打勾；
// - 打勾的是这个频道键手动选的那一项，没有手动选时是「自动」；「回复这一条…」记下的语言只管这一次回复，
//   不改变打勾（语言按钮上写的才是这一次实际会用的语言）。
// 选中后交给调用方，由翻译控制器的 setReplyTarget 写进配置（nil 表示「自动」），并清掉这次回复记下的语言。

import AppKit
import EVEOPreviewCore

/// 回复语言菜单的构建。
@MainActor
enum ReplyLanguageMenu {
    /// 构建菜单。关掉 autoenablesItems，与其他浮窗菜单一致。
    static func make(_ choice: ReplyLanguageChoice, perform: @escaping @MainActor (String?) -> Void) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        let automatic = L10n.translation.replyLanguageAuto(ReplyTargetRules.displayName(choice.automatic))
        menu.addItem(ClosureMenuItem(automatic, isChecked: choice.manual == nil) { perform(nil) })
        menu.addItem(.separator())
        var codes = ReplyTargetRules.menuLanguages.map(\.rawValue)
        // 手动选的语言不在列表里时补在末尾，让用户看得到当前生效的是哪一种。
        if let manual = choice.manual, !codes.contains(manual) { codes.append(manual) }
        for code in codes {
            menu.addItem(ClosureMenuItem(ReplyTargetRules.displayName(code), isChecked: choice.manual == code) {
                perform(code)
            })
        }
        return menu
    }
}
