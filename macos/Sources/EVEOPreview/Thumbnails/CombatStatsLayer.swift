// SPDX-License-Identifier: GPL-3.0-or-later
//
// 缩略图上的战斗统计层（docs/design-combat-stats.md 第 7 节），对应 Windows 端的 overlay_stats.rs：
// - 画在左下角，最后一行贴着底边，行数增加时向上长；不铺底色，画面照样看得见。
// - 每行是「标签 + 若干段」，段是数字或图标；画哪些行、哪种颜色由 Core 的显示模型决定，这里只管排版。
// - 窄缩略图放不下最宽的一行时，按 CombatStatsPresenter.fit 换短标签、再缩小文字，仍放不下的裁掉。
// - 游戏画面明暗不定，文字与图标先向四个斜角各偏 1 点画一遍半透明黑色当描边，再画本色。
// 内容、尺寸与边框都没变时不重画。坐标是图层默认的：原点在左下角，y 轴向上；图标的格子 y 轴向下，画时翻转。

import AppKit
import CoreText
import QuartzCore
import EVEOPreviewCore

/// 战斗统计的图层，大小与缩略图相同。
final class CombatStatsLayer: CALayer {
    /// 行高是文字大小的几倍。
    private static let lineHeight: CGFloat = 1.25
    /// 段与段之间的空隙（文字大小的倍数）。
    private static let segmentGap: CGFloat = 0.35
    /// 图标与紧跟的数字之间的空隙：比段间距小，看得出是一组。
    private static let glyphGap: CGFloat = 0.15
    /// 描边（黑色）的不透明度与偏移（点）。
    private static let outlineAlpha: CGFloat = 0.8
    private static let outlineOffset: CGFloat = 1
    /// 离边的最小距离，与离外圈边框的距离（点）。
    private static let margin: CGFloat = 5
    private static let borderGap: CGFloat = 3

    /// 文字已按界面语言取好的一行。
    private struct Line: Equatable {
        /// 完整标签。
        var label: String
        /// 放不下时换用的短标签；没有更短的写法时与 `label` 相同。
        var shortLabel: String
        /// 标签的颜色。
        var color: String
        /// 标签之后的各段。
        var segments: [CombatStatsSegment]
    }

    /// 排好的一段：离行首的距离、宽度以外的信息都在这里。
    private struct Piece {
        /// 画什么。
        enum Shape {
            /// 排好的一行文字。
            case text(CTLine)
            /// 图标。
            case glyph(CombatGlyph)
        }
        /// 离行首的横向距离。
        var x: CGFloat
        /// 本色。
        var color: CGColor
        /// 内容。
        var shape: Shape
    }

    /// 要画的各行，从上到下。
    private var lines: [Line] = []
    /// 设置的文字大小（点）。
    private var fontSize: CGFloat = 11
    /// 外圈边框的宽度（点），统计画在它里面。
    private var borderInset: CGFloat = 0

    /// 建一个隐藏的统计层。
    override init() {
        super.init()
        isHidden = true
        // 尺寸变了（缩放、悬停放大）要重画，否则系统把旧的位图拉伸到新尺寸。
        needsDisplayOnBoundsChange = true
    }

    /// Core Animation 建呈现层副本时调用，按原图层复制。
    override init(layer: Any) {
        if let other = layer as? CombatStatsLayer {
            lines = other.lines
            fontSize = other.fontSize
            borderInset = other.borderInset
        }
        super.init(layer: layer)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("不支持从归档创建")
    }

    /// 关掉全部隐式动画：数字每秒都在变，不能有渐变。
    override func action(forKey event: String) -> CAAction? {
        nil
    }

    /// 按显示模型更新；`display` 为 nil 时隐藏。内容与上次相同时不重画。
    @MainActor
    func update(_ display: CombatStatsDisplay?, borderInset inset: CGFloat) {
        let newLines = display?.lines.map { Self.localized($0) } ?? []
        let newSize = CGFloat(display?.fontSize ?? Double(fontSize))
        guard newLines != lines || newSize != fontSize || inset != borderInset else { return }
        lines = newLines
        fontSize = newSize
        borderInset = inset
        isHidden = newLines.isEmpty
        setNeedsDisplay()
    }

    /// 换到不同缩放的屏幕时更新，否则文字发虚。
    func updateContentsScale(_ scale: CGFloat) {
        guard contentsScale != scale else { return }
        contentsScale = scale
        setNeedsDisplay()
    }

    /// 按界面语言取标签。只有伤害行的标签有更短的写法（去掉「DPS」）。
    @MainActor
    private static func localized(_ line: CombatStatsLine) -> Line {
        let strings = L10n.combat
        let label: String
        var short: String?
        switch line.label {
        case .incomingDPS: (label, short) = (strings.statsLabelIncomingDPS, strings.statsLabelIncoming)
        case .outgoingDPS: (label, short) = (strings.statsLabelOutgoingDPS, strings.statsLabelOutgoing)
        case .incoming: label = strings.statsLabelIncoming
        case .outgoing: label = strings.statsLabelOutgoing
        case .repairIn: label = strings.statsLabelRepairIn
        case .repairOut: label = strings.statsLabelRepairOut
        }
        return Line(label: label, shortLabel: short ?? label, color: line.color, segments: line.segments)
    }

    // MARK: - 绘制

    override func draw(in context: CGContext) {
        let margin = max(Self.margin, borderInset + Self.borderGap)
        let available = bounds.width - 2 * margin
        guard !lines.isEmpty, available > 0 else { return }
        // 先按设置的字号量出完整标签与短标签两种排法的最宽一行，再由 Core 的规则决定怎么放。
        let full = widestRow(short: false, size: fontSize)
        let short = widestRow(short: true, size: fontSize)
        let fitted = CombatStatsPresenter.fit(full: Double(full), short: Double(short),
                                              available: Double(available), fontSize: Double(fontSize))
        var size = CGFloat(fitted.fontSize)
        // 系统字体字号越小、字距相对越宽，等比算出的字号可能仍差一点：按实际宽度每次再减 0.5，直到放下或到下限。
        let minimum = CGFloat(CombatStatsPresenter.minimumFontSize)
        while size < fontSize, size > minimum, widestRow(short: true, size: size) > available {
            size = max(size - 0.5, minimum)
        }
        let height = size * Self.lineHeight

        context.saveGState()
        defer { context.restoreGState() }
        context.clip(to: CGRect(x: margin - Self.outlineOffset, y: 0, width: available + Self.outlineOffset,
                                height: bounds.height))
        // 从最下面一行往上画。
        for (index, line) in lines.reversed().enumerated() {
            let origin = CGPoint(x: margin, y: margin + height * CGFloat(index))
            draw(row(line, short: fitted.usesShortLabels, size: size).pieces, at: origin, size: size, in: context)
        }
    }

    /// 按给定的标签与字号排版时，最宽一行的宽度。数字按预留的写法量，免得每秒变化的数字让标签长短来回跳。
    private func widestRow(short: Bool, size: CGFloat) -> CGFloat {
        lines.map { row($0, short: short, size: size, reserving: true).width }.max() ?? 0
    }

    /// 排一行：标签在最前，后面依次是各段。返回各段与总宽度。`reserving` 只用于量宽度。
    private func row(_ line: Line, short: Bool, size: CGFloat, reserving: Bool = false) -> (pieces: [Piece], width: CGFloat) {
        let label = Self.text(short ? line.shortLabel : line.label, size: size)
        var pieces = [Piece(x: 0, color: Self.color(line.color), shape: .text(label.line))]
        var x = label.width
        var afterGlyph = false
        for segment in line.segments {
            switch segment {
            case .text(let string, let color):
                // 维修行是「图标 数字 图标 数字」：数字紧跟自己的图标，组与组之间留大一点的空隙。
                x += size * (afterGlyph ? Self.glyphGap : Self.segmentGap)
                let text = Self.text(reserving ? CombatStatsPresenter.reserved(string) : string, size: size)
                pieces.append(Piece(x: x, color: Self.color(color), shape: .text(text.line)))
                x += text.width
                afterGlyph = false
            case .glyph(let glyph, let color):
                x += size * Self.segmentGap
                pieces.append(Piece(x: x, color: Self.color(color), shape: .glyph(glyph)))
                x += size
                afterGlyph = true
            }
        }
        return (pieces, x)
    }

    /// 画一行：先画整行的描边，再画本色，相邻两段的描边不会压住前一段的字。`origin` 是这一行的左下角。
    private func draw(_ pieces: [Piece], at origin: CGPoint, size: CGFloat, in context: CGContext) {
        let outline = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: Self.outlineAlpha)
        for (dx, dy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] as [(CGFloat, CGFloat)] {
            let shifted = CGPoint(x: origin.x + dx * Self.outlineOffset, y: origin.y + dy * Self.outlineOffset)
            for piece in pieces {
                draw(piece, at: shifted, size: size, color: outline, in: context)
            }
        }
        for piece in pieces {
            draw(piece, at: origin, size: size, color: piece.color, in: context)
        }
    }

    /// 用给定的颜色画一段。
    private func draw(_ piece: Piece, at origin: CGPoint, size: CGFloat, color: CGColor, in context: CGContext) {
        let height = size * Self.lineHeight
        context.setFillColor(color)
        context.setStrokeColor(color)
        switch piece.shape {
        case .text(let line):
            var ascent: CGFloat = 0
            var descent: CGFloat = 0
            CTLineGetTypographicBounds(line, &ascent, &descent, nil)
            // 文字（上沿到下沿）在行内垂直居中，再由下沿换到基线。
            context.textMatrix = .identity
            context.textPosition = CGPoint(x: origin.x + piece.x,
                                           y: origin.y + (height - ascent - descent) / 2 + descent)
            CTLineDraw(line, context)
        case .glyph(let glyph):
            let box = CGRect(x: origin.x + piece.x, y: origin.y + (height - size) / 2, width: size, height: size)
            Self.draw(glyph, in: box, context: context)
        }
    }

    /// 把一个图标画进方框，颜色用上下文当前的填充与描边色。
    private static func draw(_ glyph: CombatGlyph, in box: CGRect, context: CGContext) {
        let unit = box.width / CGFloat(CombatGlyph.grid)
        context.setLineWidth(CGFloat(CombatGlyph.stroke) * unit)
        // 格子坐标换成图层坐标：格子的 y 轴向下，图层的向上。
        func place(_ p: GlyphPoint) -> CGPoint {
            CGPoint(x: box.minX + CGFloat(p.x) * unit, y: box.maxY - CGFloat(p.y) * unit)
        }
        func circle(_ center: GlyphPoint, _ radius: Double) -> CGRect {
            let c = place(center)
            let r = CGFloat(radius) * unit
            return CGRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r)
        }
        for shape in glyph.shapes {
            switch shape {
            case .line(let points):
                context.beginPath()
                context.addLines(between: points.map(place))
                // 首尾相同的折线要闭合，拐角才接得上。
                if points.count > 2, points.first == points.last { context.closePath() }
                context.strokePath()
            case .poly(let points):
                context.beginPath()
                context.addLines(between: points.map(place))
                context.closePath()
                context.fillPath()
            case .ring(let center, let radius):
                context.strokeEllipse(in: circle(center, radius))
            case .dot(let center, let radius):
                context.fillEllipse(in: circle(center, radius))
            }
        }
    }

    /// 排一段文字，返回排版结果与宽度。颜色取上下文当前的填充色，描边与本色共用一份排版。
    /// 数字等宽，刷新时后面的内容不左右跳。
    private static func text(_ string: String, size: CGFloat) -> (line: CTLine, width: CGFloat) {
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: size, weight: .semibold),
            NSAttributedString.Key(kCTForegroundColorFromContextAttributeName as String): true,
        ]
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: string, attributes: attributes))
        return (line, CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil)))
    }

    /// `#RRGGBB` 换成 CGColor。颜色是 Core 里写死的常量，解析不会失败；真失败时用白色，不让整行消失。
    private static func color(_ hex: String) -> CGColor {
        (NSColor(hex: hex) ?? .white).cgColor
    }
}
