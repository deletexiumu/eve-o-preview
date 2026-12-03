// SPDX-License-Identifier: GPL-3.0-or-later
//
// 翻译浮窗底部的回复输入条与结果卡片（docs/design-reply-translation.md 7.2 节、7.3 节）。只按 OverlayReplyBar 的字段画，
// 不知道回复翻译的规则；点击由 InfoOverlayController 用 hit(atWindowPoint:) 判断后交给委托。
//
// 尺寸（单位是点，f 是浮窗字号，s 是第二行的字号 max(9, f - 1)）：
// - 输入条：高 f + 14，圆角 4，1 点白色边线（0.2），底色白色 0.07，鼠标停在上面时 0.12。
//   编辑中边线换成 #38BDF8，外加 2 点同色光晕（0.22），底色白色 0.12，文字区域由编辑窗口盖住。
// - 输入条的文字：左内边距 7，单行，末尾截断；占位文字白色 0.55，草稿白色 0.92（在途时 0.55）。
// - 语言按钮：在输入条内右侧，距右边 3，垂直居中，样式与标题行的频道按钮相同，文字后加「 ▾」，字号 s。
// - 结果卡片：在输入条上方隔 3，左右与输入条对齐，圆角 4，内边距上下 5、左右 6。pending、result 的底色 #38BDF8 0.12、
//   边线 0.38；failure 的底色 #FF3B30 0.14、边线 #FF7A7A 0.45、文字 #FF9C9C。
// - 卡片文字：第一行字号 f，按词折行，至多 4 行；核对行字号 s，白色 0.55，至多 2 行，超出时末尾截断。
// - 卡片按钮：右上角，从右到左是「×」（白色 0.55，宽高与主按钮同高）与主按钮（圆角 4，内边距上下 5、左右 7，
//   字号 s，字重 600，白字，底色 #2563C7，已复制时 #1F7A45）。pending 没有主按钮。卡片文字在按钮左侧折行。
// 视图是翻转的（y 轴向下）；本视图的 frame 由内容视图摆在列表下方，高度取 preferredHeight，浮窗太矮时被内容视图压低。
// 高度不够时卡片按可用的高度截短（核对行先被截掉），按钮在卡片顶部始终可见；连一行按钮都放不下时不画卡片。

import AppKit
import EVEOPreviewCore

/// 回复输入条与结果卡片。
final class ReplyBarView: NSView {
    /// 点击落在哪里（7.3 节的表）。
    enum Hit: Equatable {
        /// 输入条的文字区域。
        case textArea
        /// 语言按钮。
        case languageButton
        /// 卡片的主按钮（复制或重试）。
        case primaryButton
        /// 卡片的「×」。
        case closeButton
        /// 卡片的文字。
        case cardText
    }

    /// 编辑中的强调色。
    private static let accent = NSColor(hex: "#38BDF8") ?? .systemBlue
    /// 卡片与输入条之间的间距。
    private static let cardGap: CGFloat = 3
    /// 卡片的内边距：上下与左右。
    private static let cardPadding = NSSize(width: 6, height: 5)

    /// 输入条（底色与边线在图层上）。各容器都是翻转的，子视图的 y 从上往下算。
    private let barView = FlippedView()
    /// 编辑中的光晕：比输入条大 2 点的同色边线。
    private let glowView = NSView()
    /// 输入条里的占位文字或草稿。
    private let barLabel = ReplyBarView.makeLabel(maximumLines: 1)
    /// 语言按钮与它的文字。
    private let languageButton = FlippedView()
    private let languageLabel = ReplyBarView.makeLabel(maximumLines: 1)
    /// 结果卡片、卡片文字与核对行。
    private let cardView = FlippedView()
    private let cardLabel = ReplyBarView.makeLabel(maximumLines: 4)
    private let backLabel = ReplyBarView.makeLabel(maximumLines: 2)
    /// 卡片的主按钮与「×」。
    private let primaryButton = FlippedView()
    private let primaryLabel = ReplyBarView.makeLabel(maximumLines: 1)
    private let closeLabel = ReplyBarView.makeLabel(maximumLines: 1)

    /// 最近一次的内容；nil 时什么都不画。
    private(set) var bar: OverlayReplyBar?
    /// 内容里有卡片（与 cardView.isHidden 不同：后者还受可用高度影响）。
    private var hasCard = false
    /// 浮窗字号。
    private var fontSize = 12.0
    /// 鼠标停在输入条上：底色变亮。
    private var isBarHovered = false
    /// 鼠标停在语言按钮上：按钮底色变亮。
    private var isLanguageHovered = false

    /// 建视图：卡片在上、输入条在下，各部分的图层样式。
    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        for view in [barView, glowView, languageButton, cardView, primaryButton] { view.wantsLayer = true }
        glowView.layer?.borderWidth = 2
        glowView.layer?.borderColor = ReplyBarView.accent.withAlphaComponent(0.22).cgColor
        glowView.layer?.cornerRadius = 6
        barView.layer?.cornerRadius = 4
        barView.layer?.borderWidth = 1
        barView.addSubview(barLabel)
        languageButton.layer?.cornerRadius = 4
        languageButton.layer?.borderWidth = 1
        languageLabel.alignment = .center
        languageLabel.textColor = OverlayStyle.titleColor
        languageButton.addSubview(languageLabel)
        barView.addSubview(languageButton)
        cardView.layer?.cornerRadius = 4
        cardView.layer?.borderWidth = 1
        primaryButton.layer?.cornerRadius = 4
        primaryLabel.alignment = .center
        primaryLabel.textColor = .white
        primaryButton.addSubview(primaryLabel)
        closeLabel.alignment = .center
        closeLabel.stringValue = "×"
        closeLabel.textColor = NSColor(white: 1, alpha: 0.55)
        backLabel.textColor = NSColor(white: 1, alpha: 0.55)
        for view in [cardLabel, backLabel, primaryButton, closeLabel] { cardView.addSubview(view) }
        for view in [cardView, glowView, barView] { addSubview(view) }
        updateColors()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("不支持从 nib 创建")
    }

    /// 视图翻转：y 轴向下。
    override var isFlipped: Bool { true }

    // MARK: - 内容

    /// 显示新内容与字号；只改文字与颜色，位置由 layoutParts 摆。
    func apply(_ newBar: OverlayReplyBar?, fontSize newFontSize: Double) {
        bar = newBar
        fontSize = newFontSize
        isHidden = newBar == nil
        guard let newBar else { return }
        let secondary = CGFloat(max(OverlayStyle.minimumSecondaryFontSize, newFontSize - 1))
        barLabel.font = .systemFont(ofSize: CGFloat(newFontSize))
        languageLabel.font = .systemFont(ofSize: secondary, weight: .medium)
        languageLabel.stringValue = newBar.languageLabel + " ▾"
        // 编辑中文字由编辑窗口显示；在途时显示送去翻译的原文（暗色）；草稿为空时显示占位文字。
        let showsDraft = !newBar.draft.isEmpty
        barLabel.isHidden = newBar.isEditing
        barLabel.stringValue = showsDraft ? newBar.draft : newBar.placeholder
        let isPending: Bool
        if case .pending = newBar.card { isPending = true } else { isPending = false }
        barLabel.textColor = NSColor(white: 1, alpha: showsDraft && !isPending ? 0.92 : 0.55)
        applyCard(newBar.card, secondaryFontSize: secondary)
        updateColors()
        layoutParts()
    }

    /// 卡片的文字、核对行与按钮。
    private func applyCard(_ card: OverlayReplyCard?, secondaryFontSize: CGFloat) {
        hasCard = card != nil
        cardView.isHidden = card == nil
        backLabel.font = .systemFont(ofSize: secondaryFontSize)
        primaryLabel.font = .systemFont(ofSize: secondaryFontSize, weight: .semibold)
        closeLabel.font = .systemFont(ofSize: secondaryFontSize + 2)
        cardLabel.font = .systemFont(ofSize: CGFloat(fontSize))
        backLabel.stringValue = ""
        primaryButton.isHidden = true
        switch card {
        case .pending(let text)?:
            cardLabel.attributedStringValue = NSAttributedString(string: text, attributes: [
                .font: NSFont.systemFont(ofSize: CGFloat(fontSize)), .foregroundColor: OverlayStyle.color(for: .pending),
            ])
        case .result(let spans, let back, let button, let isCopied)?:
            let line = OverlayLine(id: 0, primary: spans, copyText: "")
            cardLabel.attributedStringValue = OverlayStyle.attributedText(for: line, fontSize: fontSize)
            backLabel.stringValue = back ?? ""
            primaryLabel.stringValue = button
            primaryButton.isHidden = false
            primaryButton.layer?.backgroundColor = (NSColor(hex: isCopied ? "#1F7A45" : "#2563C7") ?? .systemBlue).cgColor
        case .failure(let text, let button)?:
            cardLabel.attributedStringValue = NSAttributedString(string: text, attributes: [
                .font: NSFont.systemFont(ofSize: CGFloat(fontSize)),
                .foregroundColor: NSColor(hex: "#FF9C9C") ?? .systemRed,
            ])
            primaryLabel.stringValue = button
            primaryButton.isHidden = false
            primaryButton.layer?.backgroundColor = (NSColor(hex: "#2563C7") ?? .systemBlue).cgColor
        case nil:
            cardLabel.stringValue = ""
        }
        // 卡片的颜色：失败是红色，其余是蓝色。
        let isFailure: Bool
        if case .failure? = card { isFailure = true } else { isFailure = false }
        cardView.layer?.backgroundColor = (isFailure ? NSColor(hex: "#FF3B30", alpha: 0.14)
            : ReplyBarView.accent.withAlphaComponent(0.12))?.cgColor
        cardView.layer?.borderColor = (isFailure ? NSColor(hex: "#FF7A7A", alpha: 0.45)
            : ReplyBarView.accent.withAlphaComponent(0.38))?.cgColor
    }

    /// 输入条与语言按钮按编辑、悬停状态取的颜色。
    private func updateColors() {
        let editing = bar?.isEditing == true
        barView.layer?.backgroundColor = NSColor(white: 1, alpha: editing || isBarHovered ? 0.12 : 0.07).cgColor
        barView.layer?.borderColor = editing ? ReplyBarView.accent.cgColor : NSColor(white: 1, alpha: 0.2).cgColor
        glowView.isHidden = !editing
        languageButton.layer?.backgroundColor = NSColor(white: 1, alpha: isLanguageHovered ? 0.2 : 0.1).cgColor
        languageButton.layer?.borderColor = NSColor(white: 1, alpha: isLanguageHovered ? 0.34 : 0.2).cgColor
    }

    // MARK: - 尺寸与布局

    /// 浮窗字号下输入条的高度：f + 14。
    private var barHeight: CGFloat { CGFloat(fontSize) + 14 }

    /// 给定宽度时整块（卡片、间距与输入条）的高度；没有内容时为 0。
    func preferredHeight(width: CGFloat) -> CGFloat {
        guard bar != nil else { return 0 }
        guard hasCard else { return barHeight }
        return cardHeight(width: width) + ReplyBarView.cardGap + barHeight
    }

    /// 尺寸变了：重新摆放各部分。
    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        layoutParts()
    }

    /// 摆放卡片与输入条：输入条贴着底部，卡片在它上方隔 3 点。
    private func layoutParts() {
        guard bar != nil else { return }
        let width = bounds.width
        let barY = bounds.height - barHeight
        barView.frame = NSRect(x: 0, y: barY, width: width, height: barHeight)
        glowView.frame = barView.frame.insetBy(dx: -2, dy: -2)
        layoutLanguageButton()
        let textRight = languageButton.isHidden ? width - 7 : languageButton.frame.minX - 4
        let labelHeight = lineHeight(barLabel.font)
        barLabel.frame = NSRect(x: 7, y: (barHeight - labelHeight) / 2, width: max(0, textRight - 7),
                                height: labelHeight)
        // 卡片取自然高度，但不超出本视图的顶部；连上下内边距加一行按钮都放不下时不画。
        let available = barY - ReplyBarView.cardGap
        let minimum = 2 * ReplyBarView.cardPadding.height + buttonsMetrics().height
        cardView.isHidden = !hasCard || available < minimum
        guard !cardView.isHidden else { return }
        let height = min(cardHeight(width: width), available)
        cardView.frame = NSRect(x: 0, y: barY - ReplyBarView.cardGap - height, width: width, height: height)
        layoutCard()
    }

    /// 语言按钮：在输入条内右侧，距右边 3，垂直居中；宽度随文字，至多输入条宽度的一半。
    private func layoutLanguageButton() {
        let buttonLine = lineHeight(languageLabel.font)
        let height = min(barHeight - 4, buttonLine + 4)
        let padding: CGFloat = 12
        let labelWidth = ceil(languageLabel.cell?.cellSize.width ?? 0)
        let width = min(floor(barView.bounds.width * 0.5), labelWidth + padding)
        languageButton.frame = NSRect(x: barView.bounds.width - 3 - width, y: (barHeight - height) / 2,
                                      width: width, height: height)
        languageLabel.frame = NSRect(x: padding / 2, y: (height - buttonLine) / 2, width: max(0, width - padding),
                                     height: buttonLine)
    }

    /// 主按钮的尺寸：文字加内边距（上下 5、左右 7）。
    private func primarySize() -> NSSize {
        let size = primaryLabel.cell?.cellSize ?? .zero
        return NSSize(width: ceil(size.width) + 14, height: ceil(size.height) + 10)
    }

    /// 卡片右上角按钮占的宽度（含与文字之间的 6 点）与按钮的高度。
    private func buttonsMetrics() -> (width: CGFloat, height: CGFloat) {
        let primary = primarySize()
        let height = primary.height
        // 「×」宽高与主按钮同高；pending 没有主按钮。
        let width = primaryButton.isHidden ? height : primary.width + 4 + height
        return (width + 6, height)
    }

    /// 卡片的高度：上下内边距加「文字与核对行」与「按钮」里较高的一个。
    private func cardHeight(width: CGFloat) -> CGFloat {
        let buttons = buttonsMetrics()
        let textWidth = max(10, width - 2 * ReplyBarView.cardPadding.width - buttons.width)
        var textHeight = measure(cardLabel, width: textWidth, lines: 4)
        if !backLabel.stringValue.isEmpty { textHeight += 2 + measure(backLabel, width: textWidth, lines: 2) }
        return 2 * ReplyBarView.cardPadding.height + max(textHeight, buttons.height)
    }

    /// 卡片里的文字、核对行与按钮。
    private func layoutCard() {
        let padding = ReplyBarView.cardPadding
        let buttons = buttonsMetrics()
        let width = cardView.bounds.width
        let textWidth = max(10, width - 2 * padding.width - buttons.width)
        // 卡片被压低时文字按剩下的高度截短，核对行先被截掉（高度为 0 时不显示）。
        let room = max(0, cardView.bounds.height - 2 * padding.height)
        let textHeight = min(measure(cardLabel, width: textWidth, lines: 4), room)
        cardLabel.frame = NSRect(x: padding.width, y: padding.height, width: textWidth, height: textHeight)
        let backRoom = max(0, room - textHeight - 2)
        let backHeight = backLabel.stringValue.isEmpty ? 0
            : min(measure(backLabel, width: textWidth, lines: 2), backRoom)
        backLabel.frame = NSRect(x: padding.width, y: cardLabel.frame.maxY + 2, width: textWidth, height: backHeight)
        // 「×」贴右上角，主按钮在它左边隔 4 点。
        let side = buttons.height
        closeLabel.frame = NSRect(x: width - padding.width - side, y: padding.height + (side - lineHeight(closeLabel.font)) / 2,
                                  width: side, height: lineHeight(closeLabel.font))
        let primary = primarySize()
        primaryButton.frame = NSRect(x: width - padding.width - side - 4 - primary.width, y: padding.height,
                                     width: primary.width, height: primary.height)
        primaryLabel.frame = NSRect(x: 0, y: 5, width: primary.width, height: primary.height - 10)
    }

    /// 一个折行标签在给定宽度下的高度，至多 lines 行。
    private func measure(_ label: NSTextField, width: CGFloat, lines: Int) -> CGFloat {
        let maxHeight = CGFloat(lines) * lineHeight(label.font) + 2
        let measured = label.cell?.cellSize(forBounds: NSRect(x: 0, y: 0, width: width, height: maxHeight)).height
            ?? maxHeight
        return min(ceil(measured), maxHeight)
    }

    /// 一行文字的高度。
    private func lineHeight(_ font: NSFont?) -> CGFloat {
        guard let font else { return CGFloat(fontSize) * 1.25 }
        return ceil(font.ascender - font.descender + font.leading)
    }

    // MARK: - 点击与悬停

    /// 窗口坐标的点落在哪一部分；不在任何部分上时为 nil。
    func hit(atWindowPoint point: NSPoint) -> Hit? {
        guard !isHidden, bar != nil else { return nil }
        let local = convert(point, from: nil)
        if !cardView.isHidden, cardView.frame.contains(local) {
            let inCard = cardView.convert(local, from: self)
            if !primaryButton.isHidden, primaryButton.frame.contains(inCard) { return .primaryButton }
            // 「×」的点击范围是右上角整个按钮高度的方块，比文字本身大一些。
            let side = buttonsMetrics().height
            let closeRect = NSRect(x: cardView.bounds.width - ReplyBarView.cardPadding.width - side,
                                   y: ReplyBarView.cardPadding.height, width: side, height: side)
            if closeRect.contains(inCard) { return .closeButton }
            return .cardText
        }
        guard barView.frame.contains(local) else { return nil }
        let inBar = barView.convert(local, from: self)
        return languageButton.frame.contains(inBar) ? .languageButton : .textArea
    }

    /// 输入条文字区域的窗口坐标（编辑窗口盖在这里）：输入条去掉左内边距与语言按钮。
    func textAreaRectInWindow() -> NSRect? {
        guard !isHidden, bar != nil else { return nil }
        let right = languageButton.frame.minX - 4
        let rect = NSRect(x: 7, y: 1, width: max(0, right - 7), height: max(0, barView.bounds.height - 2))
        return barView.convert(rect, to: nil)
    }

    /// 语言菜单弹出的锚点（本视图翻转坐标）：语言按钮左下角下方 2 点。
    func languageMenuOrigin() -> NSPoint {
        let frame = barView.convert(languageButton.frame, to: self)
        return NSPoint(x: frame.minX, y: frame.maxY + 2)
    }

    /// 鼠标移动：更新输入条与语言按钮的悬停态，返回应显示的光标；不在本视图上时为 nil。
    func updateHover(atWindowPoint point: NSPoint) -> NSCursor? {
        let hit = hit(atWindowPoint: point)
        let barHovered = hit == .textArea || hit == .languageButton
        let languageHovered = hit == .languageButton
        if barHovered != isBarHovered || languageHovered != isLanguageHovered {
            isBarHovered = barHovered
            isLanguageHovered = languageHovered
            updateColors()
        }
        switch hit {
        case .textArea?: return .iBeam
        case .languageButton?, .primaryButton?, .closeButton?, .cardText?: return .pointingHand
        case nil: return nil
        }
    }

    /// 清除悬停态（鼠标离开浮窗或面板隐藏时）。
    func clearHover() {
        guard isBarHovered || isLanguageHovered else { return }
        isBarHovered = false
        isLanguageHovered = false
        updateColors()
    }

    // MARK: - 工具

    /// 建一个不可选中、不画背景与边框的标签，按词折行，至多 maximumLines 行，末尾截断。
    private static func makeLabel(maximumLines: Int) -> NSTextField {
        let label = NSTextField(wrappingLabelWithString: "")
        label.isEditable = false
        label.isSelectable = false
        label.drawsBackground = false
        label.isBordered = false
        label.refusesFirstResponder = true
        label.maximumNumberOfLines = maximumLines
        label.lineBreakMode = maximumLines == 1 ? .byTruncatingTail : .byWordWrapping
        label.cell?.truncatesLastVisibleLine = true
        return label
    }
}

/// y 轴向下的容器视图：卡片与输入条里的子视图按从上往下的坐标摆放。
private final class FlippedView: NSView {
    /// 视图翻转。
    override var isFlipped: Bool { true }
}
