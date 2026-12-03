// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复输入的编辑窗口（docs/design-reply-translation.md 8 节 macOS 部分）：盖在翻译浮窗输入条文字区域上的原生单行编辑框。
// - 浮窗面板的子窗口（addChildWindow），无边框的 NSPanel，styleMask 含 .nonactivatingPanel，canBecomeKey 为真，
//   层级与浮窗相同，背景透明；里面是无边框、透明背景的 NSTextField（字号 f，白字）。
// - 显示用 makeKeyAndOrderFront，不调 NSApp.activate：本应用不成为活动应用，游戏窗口仍是活动应用的窗口，
//   前台判断与缩略图的可见性规则都不受影响。收起用 orderOut，键盘焦点自动回到活动应用（游戏）。
//   浮窗面板 InfoOverlayPanel 不改，仍然永不成为 key 窗口。
// - 按键：Enter 提交、Esc 取消（输入法组字中的 Enter 与 Esc 归输入法，不会走到这里）；失去 key 时通知收起。
//   在途时编辑框只读：不能编辑，Esc 仍能取消（经窗口的 cancelOperation）。
// - 至多 500 个字符；文字变化时回调，控制器据此更新草稿。初始文字是草稿，光标在末尾。
// 编辑窗口不知道回复翻译的规则，只把按键与文字交给 InfoOverlayController。

import AppKit
import EVEOPreviewCore

/// 回复输入的编辑窗口。
final class ReplyEditorPanel: NSPanel, NSTextFieldDelegate, NSWindowDelegate {
    /// 文字变了。
    var onTextChange: ((String) -> Void)?
    /// 按了 Enter。
    var onSubmit: (() -> Void)?
    /// 按了 Esc。
    var onCancel: (() -> Void)?
    /// 失去 key（用户点了别处）。程序自己收起时不调用。
    var onResignKey: (() -> Void)?

    /// 单行编辑框。
    private let field = NSTextField(string: "")
    /// 程序正在收起窗口：这期间的失去 key 不通知。
    private var isClosing = false

    /// 建编辑窗口，暂不显示。
    init() {
        super.init(contentRect: NSRect(x: 0, y: 0, width: 100, height: 20),
                   styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
        hidesOnDeactivate = false
        canHide = false
        hasShadow = false
        isMovable = false
        isReleasedWhenClosed = false
        animationBehavior = .none
        isOpaque = false
        backgroundColor = .clear
        // 深色外观：插入点与选中的底色在深色的浮窗上看得清。
        appearance = NSAppearance(named: .darkAqua)
        delegate = self
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.textColor = .white
        field.usesSingleLineMode = true
        field.lineBreakMode = .byClipping
        field.cell?.isScrollable = true
        field.cell?.wraps = false
        field.delegate = self
        let container = NSView()
        container.addSubview(field)
        contentView = container
    }

    /// 编辑窗口要拿键盘：可以成为 key 窗口。
    override var canBecomeKey: Bool { true }

    /// 永远不成为 main 窗口。
    override var canBecomeMain: Bool { false }

    // MARK: - 显示与收起

    /// 显示或更新编辑窗口。
    ///
    /// - Parameters:
    ///   - text: 草稿。刚显示时作为初始文字；已显示时只在与编辑框不同且没有输入法组字时同步（控制器改了草稿）。
    ///   - frame: 输入条文字区域的屏幕坐标（AppKit 坐标）。
    ///   - fontSize: 浮窗字号。
    ///   - isReadOnly: 在途时只读。
    ///   - parent: 浮窗面板。
    func show(text: String, frame: NSRect, fontSize: Double, isReadOnly: Bool, parent: NSWindow) {
        let font = NSFont.systemFont(ofSize: CGFloat(fontSize))
        if field.font != font { field.font = font }
        if self.frame != frame { setFrame(frame, display: true) }
        layoutField()
        if level != parent.level { level = parent.level }
        let wasVisible = isVisible && parent.childWindows?.contains(self) == true
        if !wasVisible {
            parent.addChildWindow(self, ordered: .above)
            field.stringValue = ReplyEditorPanel.limited(text)
        } else if field.stringValue != text && !hasMarkedText {
            field.stringValue = ReplyEditorPanel.limited(text)
            moveCursorToEnd()
        }
        let editable = !isReadOnly
        if field.isEditable != editable {
            field.isEditable = editable
            field.isSelectable = true
        }
        if !wasVisible {
            // 不调 NSApp.activate：本应用不成为活动应用，游戏仍是前台应用。
            makeKeyAndOrderFront(nil)
        }
        // 可编辑时让编辑框拿到焦点，光标放在末尾（刚显示、或从只读恢复时）。
        if editable, !isFieldEditing {
            makeFirstResponder(field)
            moveCursorToEnd()
        }
    }

    /// 收起编辑窗口：从浮窗面板上摘下并 orderOut，键盘焦点回到活动应用。不触发 onResignKey。
    func hide() {
        guard isVisible || parent != nil else { return }
        isClosing = true
        parent?.removeChildWindow(self)
        orderOut(nil)
        isClosing = false
    }

    /// 编辑框占满窗口宽度，垂直居中。
    private func layoutField() {
        guard let container = contentView else { return }
        let height = ceil(field.intrinsicContentSize.height)
        field.frame = NSRect(x: 0, y: (container.bounds.height - height) / 2, width: container.bounds.width,
                             height: height)
    }

    /// 编辑框是否正在编辑（字段编辑器是 first responder）。
    private var isFieldEditing: Bool {
        guard let editor = field.currentEditor() else { return false }
        return firstResponder === editor
    }

    /// 字段编辑器里是否有输入法正在组字的文字。
    private var hasMarkedText: Bool {
        (field.currentEditor() as? NSTextView)?.hasMarkedText() == true
    }

    /// 光标移到末尾。
    private func moveCursorToEnd() {
        guard let editor = field.currentEditor() else { return }
        editor.selectedRange = NSRange(location: (field.stringValue as NSString).length, length: 0)
    }

    /// 截到 500 个字符（按字素计，与 ReplyPrompt.maxSourceCharacters 相同）。
    private static func limited(_ text: String) -> String {
        String(text.prefix(ReplyPrompt.maxSourceCharacters))
    }

    // MARK: - 按键与文字

    /// 文字变了：超过 500 个字符时截掉（组字中不截，免得打断输入法），再交给控制器。
    func controlTextDidChange(_ notification: Notification) {
        if !hasMarkedText, field.stringValue.count > ReplyPrompt.maxSourceCharacters {
            field.stringValue = ReplyEditorPanel.limited(field.stringValue)
            moveCursorToEnd()
        }
        onTextChange?(field.stringValue)
    }

    /// Enter 提交，Esc 取消；输入法组字中的这两个键由输入法处理，不会走到这里。
    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        switch commandSelector {
        case #selector(NSResponder.insertNewline(_:)):
            onSubmit?()
            return true
        case #selector(NSResponder.cancelOperation(_:)):
            onCancel?()
            return true
        default:
            return false
        }
    }

    /// 只读时字段编辑器不在，Esc 沿响应链到窗口：同样当作取消。
    override func cancelOperation(_ sender: Any?) {
        onCancel?()
    }

    /// Esc 的虚拟键码（kVK_Escape）。
    private static let escapeKeyCode: UInt16 = 53

    /// 只读时按键直接到窗口：Esc 当作取消，其余照常（不会改文字）。
    override func keyDown(with event: NSEvent) {
        if event.keyCode == ReplyEditorPanel.escapeKeyCode {
            onCancel?()
            return
        }
        super.keyDown(with: event)
    }

    /// 失去 key：用户点了别处（游戏或其他应用）。程序自己收起时不通知。
    func windowDidResignKey(_ notification: Notification) {
        guard !isClosing, isVisible else { return }
        onResignKey?()
    }
}
