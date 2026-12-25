// SPDX-License-Identifier: GPL-3.0-or-later
//
// 缩略图叠加层里的战斗统计（docs/design-combat-stats.md 第 7 节），对应 macOS 的 CombatStatsLayer：
// - 画在左下角，最后一行贴着底边，行数增加时向上长；不铺底色，画面照样看得见。
// - 每行是「标签 + 若干段」，段是数字或图标；画哪些行、哪种颜色由 Core 的显示模型决定，这里只管排版。
// - 窄缩略图放不下最宽的一行时，按 Core 的 present::fit 换短标签、再缩小文字，仍放不下的裁掉。
// - 游戏画面明暗不定，文字与图标先向四个斜角各偏 1 DIP 画一遍半透明黑色当描边，再画本色。
// 尺寸的单位：设置里的字号是 DIP，乘以显示器缩放后都是物理像素（渲染目标按 96 DPI 工作）。

//! 缩略图叠加层的战斗统计。

use eveo_core::combat_log::glyphs::{CombatGlyph, GRID, GlyphShape, STROKE};
use eveo_core::combat_log::present;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, ID2D1DCRenderTarget,
    ID2D1Factory, ID2D1PathGeometry, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_METRICS, IDWriteTextLayout};
use windows::core::Result;
use windows_numerics::Vector2;

use crate::overlay::{Renderer, brush, color, rect, wide_text};

/// 行高是文字大小的几倍。
const LINE_HEIGHT: f32 = 1.25;
/// 段与段之间的空隙（文字大小的倍数）。
const SEGMENT_GAP: f32 = 0.35;
/// 图标与紧跟的数字之间的空隙：比段间距小，看得出是一组。
const GLYPH_GAP: f32 = 0.15;
/// 描边（黑色）的不透明度与偏移（DIP）。
const OUTLINE_ALPHA: f32 = 0.8;
const OUTLINE_OFFSET: f32 = 1.0;
/// 离窗口边的最小距离，与离外圈边框的距离（DIP）。
const MARGIN: f32 = 5.0;
const BORDER_GAP: f32 = 3.0;
/// 排一行文字时给的最大宽度：足够大，永远不换行也不截断。
const UNBOUNDED: f32 = 8192.0;

/// 一行里标签之后的一段。颜色是 `0xRRGGBB`。
#[derive(Debug, Clone, PartialEq)]
pub enum OverlayStatsSegment {
    /// 数字等文字。
    Text(String, u32),
    /// 武器或维修层的图标。
    Glyph(CombatGlyph, u32),
}

/// 一行统计。
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayStatsLine {
    /// 标签，已按界面语言取好。
    pub label: String,
    /// 放不下时换用的短标签；没有更短的写法时与 `label` 相同。
    pub short_label: String,
    /// 标签的颜色，`0xRRGGBB`。
    pub color: u32,
    /// 标签之后的各段。
    pub segments: Vec<OverlayStatsSegment>,
}

/// 左下角的战斗统计。
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayStats {
    /// 各行，从上到下。
    pub lines: Vec<OverlayStatsLine>,
    /// 文字大小（DIP）。
    pub font_size: f32,
    /// 外圈边框占用的宽度（物理像素），统计画在它里面。
    pub border_inset: f32,
}

/// 排好的一段：离行首的横向位置、颜色与内容。
struct Piece {
    /// 离行首的距离。
    x: f32,
    /// 颜色，`0xRRGGBB`。
    color: u32,
    /// 画什么。
    shape: PieceShape,
}

/// 一段的内容。
enum PieceShape {
    /// 排好的文字与它的高度，画的时候在行内垂直居中。
    Text(IDWriteTextLayout, f32),
    /// 图标。
    Glyph(CombatGlyph),
}

/// 排好的一行。
struct Row {
    /// 各段，从左到右。
    pieces: Vec<Piece>,
    /// 总宽度。
    width: f32,
}

/// 量宽度用的一行：数字按 [`present::reserved`] 预留，其余不变。
fn reserved_line(line: &OverlayStatsLine) -> OverlayStatsLine {
    let mut line = line.clone();
    for segment in &mut line.segments {
        if let OverlayStatsSegment::Text(text, _) = segment {
            *text = present::reserved(text);
        }
    }
    line
}

impl Renderer {
    /// 画战斗统计。`width`、`height` 是窗口的物理像素尺寸。
    pub(crate) fn draw_stats(
        &mut self,
        target: &ID2D1DCRenderTarget,
        (width, height): (f32, f32),
        scale: f32,
        stats: &OverlayStats,
    ) -> Result<()> {
        let margin = (MARGIN * scale).max(stats.border_inset + BORDER_GAP * scale);
        let available = width - 2.0 * margin;
        if available <= 0.0 || stats.lines.is_empty() {
            return Ok(());
        }
        // 先按设置的字号量出完整标签与短标签两种排法的最宽一行，再由 Core 的规则决定怎么放。
        let size = stats.font_size * scale;
        let (mut full, mut short) = (0.0_f32, 0.0_f32);
        for line in &stats.lines {
            // 数字换成预留的写法再量，免得每秒变化的数字让标签长短来回跳。
            let line = reserved_line(line);
            full = full.max(self.stats_row(&line, false, size)?.width);
            short = short.max(self.stats_row(&line, true, size)?.width);
        }
        // 规则里的字号下限以 DIP 计，换回 DIP 再比较。
        let dip = |pixels: f32| f64::from(pixels / scale);
        let (use_short, fitted) =
            present::fit(dip(full), dip(short), dip(available), f64::from(stats.font_size));
        let size = fitted as f32 * scale;

        let line_height = size * LINE_HEIGHT;
        let top = height - margin - line_height * stats.lines.len() as f32;
        let clip = rect(margin - OUTLINE_OFFSET * scale, 0.0, width - margin, height);
        // SAFETY: 与函数末尾的 PopAxisAlignedClip 配对；中间的错误先收下，弹出之后再返回。
        unsafe { target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        let mut drawn = Ok(());
        for (index, line) in stats.lines.iter().enumerate() {
            let y = top + line_height * index as f32;
            drawn = self
                .stats_row(line, use_short, size)
                .and_then(|row| self.draw_row(target, &row, (margin, y), size, scale));
            if drawn.is_err() {
                break;
            }
        }
        // SAFETY: 与上面的 PushAxisAlignedClip 配对。
        unsafe { target.PopAxisAlignedClip() };
        drawn
    }

    /// 排一行：标签在最前，后面依次是各段。
    fn stats_row(&mut self, line: &OverlayStatsLine, short: bool, size: f32) -> Result<Row> {
        let label = if short { &line.short_label } else { &line.label };
        let mut pieces = Vec::with_capacity(line.segments.len() + 1);
        let (layout, mut x, text_height) = self.stats_text(label, size)?;
        pieces.push(Piece {
            x: 0.0,
            color: line.color,
            shape: PieceShape::Text(layout, text_height),
        });
        let mut after_glyph = false;
        for segment in &line.segments {
            // 维修行是「图标 数字 图标 数字」：数字紧跟自己的图标，组与组之间留大一点的空隙。
            let is_text = matches!(segment, OverlayStatsSegment::Text(..));
            x += size
                * if after_glyph && is_text {
                    GLYPH_GAP
                } else {
                    SEGMENT_GAP
                };
            let (piece, advance) = match segment {
                OverlayStatsSegment::Text(text, color) => {
                    let (layout, width, height) = self.stats_text(text, size)?;
                    let shape = PieceShape::Text(layout, height);
                    (
                        Piece {
                            x,
                            color: *color,
                            shape,
                        },
                        width,
                    )
                }
                OverlayStatsSegment::Glyph(glyph, color) => {
                    let shape = PieceShape::Glyph(*glyph);
                    (
                        Piece {
                            x,
                            color: *color,
                            shape,
                        },
                        size,
                    )
                }
            };
            pieces.push(piece);
            x += advance;
            after_glyph = !is_text;
        }
        Ok(Row { pieces, width: x })
    }

    /// 排一段文字，返回排版结果、宽与高。用标题的格式：半粗、不换行。
    fn stats_text(&mut self, text: &str, size: f32) -> Result<(IDWriteTextLayout, f32, f32)> {
        let format = self.format(size.max(1.0), true)?;
        // SAFETY: 文字与格式在调用期间有效；metrics 是有效的输出位置。
        unsafe {
            let layout = self
                .dwrite
                .CreateTextLayout(&wide_text(text), &format, UNBOUNDED, UNBOUNDED)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok((layout, metrics.widthIncludingTrailingWhitespace, metrics.height))
        }
    }

    /// 画一行：先画整行的描边，再画本色，相邻两段的描边不会压住前一段的字。
    fn draw_row(
        &self,
        target: &ID2D1DCRenderTarget,
        row: &Row,
        (left, top): (f32, f32),
        size: f32,
        scale: f32,
    ) -> Result<()> {
        let outline = brush(target, color(0, OUTLINE_ALPHA))?;
        let offset = OUTLINE_OFFSET * scale;
        let corners = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)];
        for (dx, dy) in corners {
            let origin = (left + dx * offset, top + dy * offset);
            for piece in &row.pieces {
                self.draw_piece(target, piece, origin, size, &outline)?;
            }
        }
        for piece in &row.pieces {
            let fill = brush(target, color(piece.color, 1.0))?;
            self.draw_piece(target, piece, (left, top), size, &fill)?;
        }
        Ok(())
    }

    /// 用给定的画刷画一段。`origin` 是这一行的左上角。
    fn draw_piece(
        &self,
        target: &ID2D1DCRenderTarget,
        piece: &Piece,
        (left, top): (f32, f32),
        size: f32,
        fill: &ID2D1SolidColorBrush,
    ) -> Result<()> {
        let line_height = size * LINE_HEIGHT;
        let x = left + piece.x;
        match &piece.shape {
            PieceShape::Text(layout, height) => {
                let origin = Vector2 {
                    X: x,
                    Y: top + (line_height - height) / 2.0,
                };
                // SAFETY: 排版结果与画刷在调用期间有效。
                unsafe { target.DrawTextLayout(origin, layout, fill, D2D1_DRAW_TEXT_OPTIONS_NONE) };
                Ok(())
            }
            PieceShape::Glyph(glyph) => {
                let origin = (x, top + (line_height - size) / 2.0);
                draw_glyph(&self.d2d, target, *glyph, origin, size, fill)
            }
        }
    }
}

/// 把一个图标画进边长 `size` 的方框，`origin` 是方框的左上角。
fn draw_glyph(
    factory: &ID2D1Factory,
    target: &ID2D1DCRenderTarget,
    glyph: CombatGlyph,
    (left, top): (f32, f32),
    size: f32,
    fill: &ID2D1SolidColorBrush,
) -> Result<()> {
    let unit = size / GRID;
    let stroke = STROKE * unit;
    // 格子坐标换成像素。
    let place = |(x, y): (f32, f32)| Vector2 {
        X: left + x * unit,
        Y: top + y * unit,
    };
    let circle = |x: f32, y: f32, radius: f32| D2D1_ELLIPSE {
        point: place((x, y)),
        radiusX: radius * unit,
        radiusY: radius * unit,
    };
    for shape in glyph.shapes() {
        // SAFETY: 几何、椭圆与画刷在调用期间有效。
        unsafe {
            match *shape {
                GlyphShape::Line(points) => {
                    let geometry = path(factory, points, false, place)?;
                    target.DrawGeometry(&geometry, fill, stroke, None);
                }
                GlyphShape::Poly(points) => {
                    let geometry = path(factory, points, true, place)?;
                    target.FillGeometry(&geometry, fill, None);
                }
                GlyphShape::Ring(x, y, radius) => {
                    target.DrawEllipse(&circle(x, y, radius), fill, stroke, None);
                }
                GlyphShape::Dot(x, y, radius) => target.FillEllipse(&circle(x, y, radius), fill),
            }
        }
    }
    Ok(())
}

/// 由格子坐标的点列建一条路径：`filled` 是填充的多边形，否则是折线（首尾相同时闭合，拐角才接得上）。
fn path(
    factory: &ID2D1Factory,
    points: &[(f32, f32)],
    filled: bool,
    place: impl Fn((f32, f32)) -> Vector2,
) -> Result<ID2D1PathGeometry> {
    let closed = filled || (points.len() > 2 && points.first() == points.last());
    // 闭合折线的最后一点与起点重合，交给 EndFigure 去连。
    let points = if closed && !filled {
        &points[..points.len() - 1]
    } else {
        points
    };
    let placed: Vec<Vector2> = points.iter().copied().map(place).collect();
    // SAFETY: 点列在调用期间有效；BeginFigure 与 EndFigure 成对，Close 之后不再写入。
    unsafe {
        let geometry = factory.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        if let Some((first, rest)) = placed.split_first() {
            let begin = if filled {
                D2D1_FIGURE_BEGIN_FILLED
            } else {
                D2D1_FIGURE_BEGIN_HOLLOW
            };
            sink.BeginFigure(*first, begin);
            sink.AddLines(rest);
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
        }
        sink.Close()?;
        Ok(geometry)
    }
}
