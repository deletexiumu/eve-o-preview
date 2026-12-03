// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一个浮窗面板的控制器（docs/macos/design-intel-translate.md 8.3～8.7 节）：持有面板、内容视图与手势状态机，
// 按呈现更新面板的位置、层级、外观与可见性，把内容交给内容视图，弹出右键菜单。
// - 层级的取法与缩略图相同：不置顶是 normal，置顶是 floating，盖在原生全屏客户端上时用 ThumbnailPanel.fullScreenLevel。
// - 不透明度只给内容视图的背景图层，面板的 alphaValue 保持 1，文字始终不透明（Q21）。
// - 拖动中（isInteracting）不应用呈现里的 frame，保留手势设的实际位置。
// - 面板不知道预警与翻译的区别，也不知道链接指向哪里。
// - 回复翻译（docs/design-reply-translation.md 7.3 节、8 节）：内容带 reply 时，不带修饰键的左键先让缩放用的边缘带
//   优先，再看输入条与卡片；内容的 isEditing 为真且面板可见时，在输入条的文字区域上放编辑窗口（ReplyEditorPanel，
//   面板的子窗口），否则收起。面板被隐藏或关闭时收起编辑窗口并通知委托 endEditing。

import AppKit
import EVEOPreviewCore
import EVEOPreviewPlatform

/// 一个浮窗面板的控制器。
@MainActor
final class InfoOverlayController {
    /// 浮窗的种类。
    let kind: OverlayKind
    /// 面板。
    let panel: InfoOverlayPanel
    /// 内容视图。
    let contentView: InfoOverlayContentView
    /// 手势状态机。
    let interaction: OverlayInteraction
    /// 最近一次应用的呈现。
    private(set) var presentation: OverlayPresentation
    /// 最近一次的内容；回复的编辑窗口据它显示或收起。
    private var content: OverlayContent?
    /// 回复输入的编辑窗口；第一次要用时才建。
    private var replyEditor: ReplyEditorPanel?
    /// 委托（协调器）：拖动与菜单的结果交给它。
    weak var delegate: InfoOverlayDelegate? {
        didSet { interaction.delegate = delegate }
    }

    /// 用初始呈现建面板，暂不显示；随后调用 `apply` 决定是否显示。
    init(presentation: OverlayPresentation, delegate: InfoOverlayDelegate?) {
        kind = presentation.kind
        self.presentation = presentation
        let frame = CoordinateConversion.appKitFrame(presentation.frame)
        panel = InfoOverlayPanel(frame: frame)
        contentView = InfoOverlayContentView(frame: NSRect(origin: .zero, size: frame.size))
        contentView.autoresizingMask = [.width, .height]
        panel.contentView = contentView
        interaction = OverlayInteraction(kind: presentation.kind)
        self.delegate = delegate
        interaction.delegate = delegate
        panel.interaction = interaction
        interaction.setLiveFrame = { [weak self] rect in self?.setLiveFrame(rect) }
        interaction.showMenu = { [weak self] event in self?.showMenu(for: event) }
        interaction.plainClick = { [weak self] event in self?.handlePlainClick(event) ?? false }
        // 鼠标停在边缘带上时显示缩放光标；规则与左键按下时相同（布局锁定时不显示）。
        contentView.cursorEdges = { [weak self] in self?.interaction.hoverEdges() ?? [] }
        // 输入条摆放之后（内容更新、面板缩放），编辑窗口跟着输入条走。
        contentView.onReplyLayout = { [weak self] in self?.syncReplyEditor() }
        contentView.applyAppearance(opacity: presentation.opacity, fontSize: presentation.fontSize)
        contentView.applyLockState(presentation.isLocked)
    }

    /// 面板当前是否可见。
    var isVisible: Bool { panel.isVisible }

    /// 面板当前的 frame，Core 坐标。
    var currentFrame: ScreenRect {
        CoordinateConversion.screenRect(appKitFrame: panel.frame)
    }

    /// 应用一个呈现：外观、可见性、frame 与层级。
    ///
    /// - Parameters:
    ///   - newPresentation: 规划器给出的呈现。
    ///   - isInteracting: 正在拖动时为真；此时不应用 frame。
    func apply(_ newPresentation: OverlayPresentation, isInteracting: Bool) {
        presentation = newPresentation
        contentView.applyAppearance(opacity: newPresentation.opacity, fontSize: newPresentation.fontSize)
        contentView.applyLockState(newPresentation.isLocked)
        guard newPresentation.isVisible else {
            if panel.isVisible {
                // 拖动中被隐藏时取消拖动：协调器同时清掉它的交互状态，松开鼠标时不再提交。
                interaction.cancel()
                // 隐藏的面板收不到 mouseExited：鼠标正停在边缘带或频道按钮上时，光标与悬停态要在这里恢复。
                contentView.resetHoverAndCursor()
                // 浮窗被隐藏：收起编辑窗口，回复回到非编辑（在途的请求继续）。
                closeReplyEditor(notify: true)
                panel.orderOut(nil)
            }
            return
        }
        if !isInteracting {
            let frame = CoordinateConversion.appKitFrame(newPresentation.frame)
            if panel.frame != frame { panel.setFrame(frame, display: true) }
        }
        let level: NSWindow.Level
        if !newPresentation.isAlwaysOnTop {
            level = .normal
        } else {
            level = newPresentation.isOverFullScreen ? ThumbnailPanel.fullScreenLevel : .floating
        }
        if panel.level != level { panel.level = level }
        if !panel.isVisible {
            // 本应用几乎不在前台，orderFront 对非活动应用无效，所以用 orderFrontRegardless；不激活本应用。
            panel.orderFrontRegardless()
            contentView.refreshLockEffect()
        }
        // 层级可能变了（置顶、盖住全屏客户端）：编辑窗口跟着面板。
        syncReplyEditor()
    }

    /// 显示新内容；回复的编辑窗口按内容显示或收起。
    func setContent(_ content: OverlayContent) {
        self.content = content
        contentView.setContent(content)
        syncReplyEditor()
    }

    /// 拖动中直接设置面板 frame，不经过规划器。
    private func setLiveFrame(_ rect: ScreenRect) {
        panel.setFrame(CoordinateConversion.appKitFrame(rect), display: true)
    }

    /// 不带修饰键的左键：点在新消息条上时回到最新，点在频道切换按钮上时通知委托弹菜单，
    /// 点在回复输入条或卡片上时交给委托（7.3 节，边缘带优先），否则交还给面板。
    private func handlePlainClick(_ event: NSEvent) -> Bool {
        let point = event.locationInWindow
        if contentView.isChannelButton(atWindowPoint: point) {
            delegate?.overlayChannelSwitcherClicked(for: kind)
            return true
        }
        if let hit = contentView.replyHit(atWindowPoint: point), !isOnResizeBand() {
            handleReplyClick(hit)
            return true
        }
        guard contentView.isNewMessagesBar(atWindowPoint: point) else { return false }
        contentView.scrollToLatest()
        return true
    }

    /// 在频道切换按钮下方弹出原生菜单；面板不可见时不弹。菜单关闭后恢复按钮悬停态。
    func showChannelMenu(_ menu: NSMenu) {
        guard panel.isVisible else { return }
        menu.popUp(positioning: nil, at: contentView.channelButtonMenuOrigin(), in: contentView)
        contentView.resetHoverAndCursor()
    }

    /// 在回复语言按钮下方弹出原生菜单；面板不可见时不弹。菜单关闭后恢复悬停态。
    func showReplyLanguageMenu(_ menu: NSMenu) {
        guard panel.isVisible else { return }
        menu.popUp(positioning: nil, at: contentView.replyLanguageMenuOrigin(), in: contentView)
        contentView.resetHoverAndCursor()
    }

    /// 右键单击：按光标下的那一行建菜单并弹出。翻译浮窗另有回复翻译的两项。
    private func showMenu(for event: NSEvent) {
        let model = OverlayContextMenu.Model(isLocked: presentation.isLocked,
                                             line: contentView.line(atWindowPoint: event.locationInWindow),
                                             showsReplyBar: delegate?.overlayShowsReplyBar(kind))
        let kind = self.kind
        let menu = OverlayContextMenu.make(model) { [weak self] action in
            switch action {
            case .scrollToLatest: self?.contentView.scrollToLatest()
            case .delegate(let action): self?.delegate?.overlayMenuAction(action, for: kind)
            }
        }
        NSMenu.popUpContextMenu(menu, with: event, for: contentView)
    }

    /// 关闭面板：浮窗被关掉或退出时调用。
    func close() {
        closeReplyEditor(notify: true)
        replyEditor?.close()
        replyEditor = nil
        contentView.onReplyLayout = nil
        contentView.cursorEdges = nil
        contentView.resetHoverAndCursor()
        interaction.cancel()
        panel.interaction = nil
        panel.orderOut(nil)
        panel.close()
    }

    // MARK: - 回复翻译

    /// 按下的位置是否在缩放用的边缘带上（布局锁定时没有边缘带）。边缘带优先于输入条的点击（7.3 节）。
    private func isOnResizeBand() -> Bool {
        guard let context = delegate?.overlayDragContext(for: kind),
              case .resize = EdgeGrip.plainPress(at: OverlayInteraction.mouseLocation(), in: context.startFrame,
                                                 allowsResize: true, isLocked: context.isLocked) else { return false }
        return true
    }

    /// 输入条与卡片的点击（7.3 节的表）。
    private func handleReplyClick(_ hit: ReplyBarView.Hit) {
        switch hit {
        case .textArea:
            // 编辑中点到输入条的边线或左内边距（编辑框没盖住的地方）：不再 begin，免得清掉「回复这一条…」的语言。
            guard content?.reply?.isEditing != true else { return }
            delegate?.overlayReplyAction(.begin, for: kind)
        case .languageButton:
            delegate?.overlayReplyLanguageClicked(for: kind)
        case .primaryButton:
            // 结果卡片的主按钮是复制，失败卡片的是重试。
            if case .failure? = content?.reply?.card {
                delegate?.overlayReplyAction(.retry, for: kind)
            } else {
                delegate?.overlayReplyAction(.copy, for: kind)
            }
        case .closeButton:
            delegate?.overlayReplyAction(.dismiss, for: kind)
        case .cardText:
            delegate?.overlayReplyAction(.edit, for: kind)
        }
    }

    /// 按内容显示、移动或收起编辑窗口：isEditing 为真且面板可见时盖在输入条的文字区域上，否则收起。
    private func syncReplyEditor() {
        guard let bar = content?.reply, bar.isEditing, panel.isVisible else {
            closeReplyEditor(notify: false)
            return
        }
        // 输入条窄到放不下编辑框：收起编辑窗口并结束编辑，免得状态停在「编辑中」而没有编辑框。
        guard let rect = contentView.replyTextAreaRectInWindow(), rect.width > 0 else {
            closeReplyEditor(notify: true)
            return
        }
        let editor = replyEditor ?? makeReplyEditor()
        let isPending: Bool
        if case .pending = bar.card { isPending = true } else { isPending = false }
        editor.show(text: bar.draft, frame: panel.convertToScreen(rect), fontSize: presentation.fontSize,
                    isReadOnly: isPending, parent: panel)
    }

    /// 建编辑窗口，把它的按键与文字交给委托。
    private func makeReplyEditor() -> ReplyEditorPanel {
        let editor = ReplyEditorPanel()
        let kind = self.kind
        editor.onTextChange = { [weak self] text in self?.delegate?.overlayReplyAction(.draftChanged(text), for: kind) }
        editor.onSubmit = { [weak self] in self?.delegate?.overlayReplyAction(.submit, for: kind) }
        editor.onCancel = { [weak self] in self?.delegate?.overlayReplyAction(.cancel, for: kind) }
        editor.onResignKey = { [weak self] in self?.delegate?.overlayReplyAction(.endEditing, for: kind) }
        replyEditor = editor
        return editor
    }

    /// 收起编辑窗口（orderOut，焦点回到游戏）。notify 为真且内容仍在编辑时通知委托 endEditing
    /// （浮窗被隐藏或关闭：回复回到非编辑，在途的请求继续）。
    private func closeReplyEditor(notify: Bool) {
        // hide() 自己判断是否需要收起：可见或仍挂在面板上（不可见的子窗口会随面板再次出现）都收起。
        replyEditor?.hide()
        if notify, content?.reply?.isEditing == true { delegate?.overlayReplyAction(.endEditing, for: kind) }
    }
}
