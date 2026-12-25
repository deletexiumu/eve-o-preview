// SPDX-License-Identifier: GPL-3.0-or-later
//
// 设置窗口的「客户端」页（架构文档 7.4 节）：在线客户端与配置里出现过的角色。
// 角色列表（含手动调整顺序）在 CharacterListSection.swift。
// 顶部是「全部隐藏」开关、它的快捷键（键盘组合或修饰键加鼠标按键）与快捷键的生效范围。
// 登录界面的客户端没有角色名，不能按角色设置，只列出来供核对。

import SwiftUI
import EVEOPreviewCore

/// 「客户端」页。
struct ClientsPage: View {
    /// 视图模型。
    let model: SettingsViewModel

    var body: some View {
        Form {
            hideAllSection
            CharacterListSection(model: model)
            if !model.loginClients.isEmpty {
                loginSection
            }
        }
        .formStyle(.grouped)
    }

    /// 「全部隐藏」开关、快捷键与生效范围。
    ///
    /// 开关是会话状态，不写进配置，重启后恢复显示；快捷键与「切换与热键」页的同一项是同一份配置。
    private var hideAllSection: some View {
        let slot = HotkeySlot.toggleHideAll
        let list = model.hotkeys(for: slot)
        // 全部快捷键的范围一致时取它；还没有快捷键时按全局显示（新录的一条也写成全局）；不一致时不选中任何一项。
        let common = model.commonHotkeyScope(for: slot) ?? (list.isEmpty ? .global : nil)
        return Section {
            Toggle(L10n.settings.hideAllThumbnails, isOn: model.hideAllBinding)
            LabeledContent(L10n.settings.hideAllHotkeyLabel) {
                // 逐行的范围菜单关掉，由下面的单选按钮统一设置；新录的一条跟随当前范围，默认全局。
                HotkeyListEditor(model: model, slot: slot, showsScopeMenu: false, newHotkeyScope: common ?? .global)
            }
            // 与「切换与热键」页的默认范围用同一个单选控件与选项文字，两页的范围含义一致。
            // 范围不一致时（手改配置）两项都不选中；选一项即把全部快捷键统一成它。
            ScopeRadioPicker(label: L10n.settings.hideAllScopeLabel, selection: Binding<HotkeyScope?>(
                get: { common },
                set: { scope in if let scope { model.setScopeOfAllHotkeys(scope, for: slot) } }))
                // 没有快捷键时没有可改的范围。
                .disabled(list.isEmpty)
        } header: {
            PageHeader(title: L10n.settings.pageClients, subtitle: L10n.settings.clientsSubtitle)
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                Text(L10n.settings.hideAllHotkeyFooter)
                // 有鼠标快捷键时提醒权限与吞掉按键（与「切换与热键」页的说明相同）。
                if list.contains(where: { HotkeySpec(string: $0)?.hotkey.isMouse == true }) {
                    Text(L10n.hotkeys.mouseHotkeyHint)
                }
            }
            .font(.caption)
            .foregroundStyle(.secondary)
        }
    }

    /// 在线的登录与未知客户端。
    private var loginSection: some View {
        Section(L10n.settings.loginClientsHeader) {
            // 显示名是 `EVE` 或 `EVE (<pid>)`，与缩略图标题一致。
            ForEach(model.loginClients) { client in
                Label(TitleParser.title(for: client.identity, pid: client.pid), systemImage: "person.crop.circle.badge.questionmark")
            }
        }
    }
}
