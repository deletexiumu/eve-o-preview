// SPDX-License-Identifier: GPL-3.0-or-later
//
// 输入法候选框跟随的规则（docs/design-ime-follow.md 第 3 节），与 macOS 的 ImeFollow 目录对应：
// - anchor：什么算单击、锚点怎么记、多开时怎么取用（3.1 节、3.2 节），用例与 macOS 共用；
// - 这里：告诉系统的输入位置（3.5 节），以及哪些键盘布局要处理（3.4 节），都只有 Windows 用；
// - timing：告诉系统位置的时刻（第 4 节，Windows 独有）。
// 坐标是全局屏幕坐标（左上原点、y 向下），Windows 上是物理像素。
// macOS 自己移动候选框，要知道它的尺寸（3.3 节）；Windows 只报告输入位置，摆放由各输入法完成，所以规则不同。

//! 输入法候选框跟随 EVE 里的输入位置。

pub mod anchor;
pub mod timing;

pub use anchor::ImeAnchorBook;
pub use timing::RearmSchedule;

use crate::geometry::{ScreenPoint, ScreenRect};

/// 候选框与工作区下边缘至少留这么宽（逻辑像素，下同）。
const MARGIN: f64 = 8.0;
/// 候选框左边比锚点偏左这么多：第一个候选词的编号大致对着单击的位置。
const SHIFT_LEFT: f64 = 16.0;
/// 输入行的下边与锚点的距离：EVE 自己在这一行画正在输入的拼音，候选框要让出来。
const LINE_BELOW: f64 = 26.0;
/// 输入行的上边与锚点的距离。单击输入框底边时，拼音画在锚点上方。
const LINE_ABOVE: f64 = 65.0;
/// 输入行的宽度，只供输入法避让，取多少影响不大。
const LINE_WIDTH: f64 = 200.0;
/// 组字位置与锚点的距离。只看组字位置的输入法把候选框放在它下方 9～26 像素处，加上这段正好让出输入行。
const COMPOSITION_BELOW: f64 = 10.0;
/// 横排候选框的下边到组字位置的最大距离：实测最大的是搜狗输入法，9 像素的间隔加 79 像素高。
const COMPOSITION_EXTENT: f64 = 88.0;
/// 提到输入行上方时，给微信输入法的避让范围的高度。它紧贴候选框上边，只求不与候选框重叠。
const RAISED_LINE: f64 = 20.0;
/// 还没有锚点时用的位置：离客户区左边、下边这么远。
const DEFAULT_INSET: (f64, f64) = (40.0, 30.0);

/// 告诉系统的输入位置（3.5 节）。各输入法看的项目不同，两种都要给。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImePosition {
    /// 组字位置。搜狗、小狼毫只看这一项。
    pub composition: ScreenPoint,
    /// 候选框的位置。微软的日语、韩语输入法与 Google 日语输入法只看这一项。
    pub candidate: ScreenPoint,
    /// 候选框要避让的输入行。
    pub exclude: ScreenRect,
}

/// 按锚点算出告诉系统的输入位置。`area` 是锚点所在显示器的工作区，`scale` 是它的缩放。
///
/// 认得避让范围的输入法自己会在屏幕底部翻到上方。只看组字位置的输入法不会，它们只把候选框夹在工作区里，
/// 会盖住输入行；所以下方放不下一行候选词时，把组字位置提到输入行上方。
///
/// `wetype`：正在用的可能是微信输入法。它看候选位置却不会翻上去，要把候选位置与避让范围也提上去。
/// 不对所有输入法都这样做：日语、韩语的候选框是竖排的，提上去反而可能盖住输入行，它们自己翻得更准。
pub fn ime_position(anchor: ScreenPoint, area: ScreenRect, scale: f64, wetype: bool) -> ImePosition {
    let left = anchor.x - SHIFT_LEFT * scale;
    let (top, bottom) = (anchor.y - LINE_ABOVE * scale, anchor.y + LINE_BELOW * scale);
    let below = anchor.y + COMPOSITION_BELOW * scale;
    let extent = COMPOSITION_EXTENT * scale;
    let fits = below + extent <= area.max_y() - MARGIN * scale;
    let raised = top - extent;
    // 避让范围的上边与下边；候选位置总在它的下边。
    let line = if fits || !wetype {
        (top, bottom)
    } else {
        (raised - RAISED_LINE * scale, raised)
    };
    ImePosition {
        composition: ScreenPoint::new(left, if fits { below } else { raised }),
        candidate: ScreenPoint::new(left, line.1),
        exclude: ScreenRect::new(left, line.0, LINE_WIDTH * scale, line.1 - line.0),
    }
}

/// 还没有锚点时的位置：客户区左下角，EVE 的聊天框默认在那里。
///
/// 不能不给：有的输入法（Google 日语输入法）拿不到位置就不显示候选框。
pub fn default_anchor(client: ScreenRect, scale: f64) -> ScreenPoint {
    ScreenPoint::new(
        client.min_x() + DEFAULT_INSET.0 * scale,
        client.max_y() - DEFAULT_INSET.1 * scale,
    )
}

/// 键盘布局的语言（LANGID）是否要用输入法组字：主语言是中文、日文或韩文（3.4 节，Windows）。
pub fn uses_ime(lang_id: u16) -> bool {
    // LANGID 的低 10 位是主语言，高位是地区（简体、繁体等），只看主语言。
    matches!(lang_id & 0x3FF, 0x04 | 0x11 | 0x12)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1920×1080 的显示器，底部是 48 像素的任务栏。
    const AREA: ScreenRect = ScreenRect::new(0.0, 0.0, 1920.0, 1032.0);

    /// 屏幕中部：组字位置在单击点下方，避让范围盖住单击点上下的输入行。
    #[test]
    fn middle_of_screen() {
        let p = ime_position(ScreenPoint::new(500.0, 400.0), AREA, 1.0, false);
        assert_eq!(p.composition, ScreenPoint::new(484.0, 410.0));
        assert_eq!(p.candidate, ScreenPoint::new(484.0, 426.0));
        assert_eq!(p.exclude, ScreenRect::new(484.0, 335.0, 200.0, 91.0));
    }

    /// 屏幕底部：组字位置提到输入行上方，候选位置不变（由输入法按避让范围翻上去）。
    #[test]
    fn bottom_of_screen() {
        // 正好放得下：926 + 10 + 88 = 1032 − 8。
        let fits = ime_position(ScreenPoint::new(500.0, 926.0), AREA, 1.0, false);
        assert_eq!(fits.composition.y, 936.0);
        let above = ime_position(ScreenPoint::new(500.0, 927.0), AREA, 1.0, false);
        assert_eq!(above.composition.y, 927.0 - 65.0 - 88.0);
        assert_eq!(above.candidate.y, 953.0);
    }

    /// 微信输入法在屏幕底部：候选位置与避让范围也提上去；放得下时与别的输入法一样。
    #[test]
    fn wetype_at_bottom() {
        let anchor = ScreenPoint::new(500.0, 1000.0);
        let p = ime_position(anchor, AREA, 1.0, true);
        assert_eq!(p.composition.y, 847.0);
        assert_eq!(p.candidate.y, 847.0);
        assert_eq!(p.exclude, ScreenRect::new(484.0, 827.0, 200.0, 20.0));
        let middle = ScreenPoint::new(500.0, 400.0);
        assert_eq!(
            ime_position(middle, AREA, 1.0, true),
            ime_position(middle, AREA, 1.0, false)
        );
    }

    /// 间距随显示器缩放放大。
    #[test]
    fn scaled_display() {
        let p = ime_position(ScreenPoint::new(500.0, 400.0), AREA, 1.5, false);
        assert_eq!(p.composition, ScreenPoint::new(476.0, 415.0));
        assert_eq!(p.exclude, ScreenRect::new(476.0, 302.5, 300.0, 136.5));
    }

    /// 没有单击过时用客户区左下角。
    #[test]
    fn default_is_bottom_left() {
        let client = ScreenRect::new(100.0, 50.0, 1600.0, 900.0);
        assert_eq!(default_anchor(client, 1.0), ScreenPoint::new(140.0, 920.0));
    }
}
