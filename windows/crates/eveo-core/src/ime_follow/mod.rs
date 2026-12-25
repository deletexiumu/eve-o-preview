// SPDX-License-Identifier: GPL-3.0-or-later
//
// 输入法候选框跟随的规则（docs/design-ime-follow.md 第 3 节），与 macOS 的 ImeFollow 目录对应：
// - anchor：什么算单击、锚点怎么记、多开时怎么取用（3.1 节、3.2 节）；
// - 这里：候选框摆在锚点旁边的哪里、可用范围取多大（3.3 节），以及哪些键盘布局要处理（3.4 节）；
// - timing：补发「显示候选框」消息的时刻与防争抢的计数（第 4 节，Windows 独有）。
// 坐标是全局屏幕坐标（左上原点、y 向下），Windows 上是物理像素。用例在 shared/fixtures/ime-follow，两端共用。

//! 输入法候选框跟随 EVE 里的输入位置。

pub mod anchor;
pub mod timing;

pub use anchor::ImeAnchorBook;
pub use timing::{MoveGuard, RearmSchedule};

use crate::geometry::{ScreenInfo, ScreenPoint, ScreenRect, ScreenSize, nearest_screen};

/// 候选框与可用范围边缘至少留这么宽（逻辑像素，下同）。
const MARGIN: f64 = 8.0;
/// 候选框左边比锚点偏左这么多：第一个候选词的编号大致对着单击的位置。
const SHIFT_LEFT: f64 = 16.0;
/// 放在下方时，候选框上边与锚点的距离：让出 EVE 画拼音的那一行。
const GAP_BELOW: f64 = 26.0;
/// 翻到上方时，候选框下边与锚点的距离。
const GAP_ABOVE: f64 = 38.0;
/// 窗口盖满显示器的判定误差。
const COVER_TOLERANCE: f64 = 1.0;

/// 候选框的左上角（3.3 节）。`area` 是允许摆放的范围，`scale` 是显示器缩放（macOS 恒为 1）。
///
/// 默认放在锚点下方，放不下时翻到上方；最后夹进 `area`。返回小数，取整由平台层做。
pub fn candidate_origin(anchor: ScreenPoint, size: ScreenSize, area: ScreenRect, scale: f64) -> ScreenPoint {
    let margin = MARGIN * scale;
    let x = clamp(
        anchor.x - SHIFT_LEFT * scale,
        area.min_x() + margin,
        area.max_x() - size.width - margin,
    );
    // 屏幕底部放不下：翻到输入行上方，EVE 的聊天框常在屏幕最下面，这是常见情况。
    let below = anchor.y + GAP_BELOW * scale;
    let y = if below + size.height > area.max_y() - margin {
        anchor.y - size.height - GAP_ABOVE * scale
    } else {
        below
    };
    let y = clamp(y, area.min_y() + margin, area.max_y() - size.height - margin);
    ScreenPoint::new(x, y)
}

/// 夹到 [low, high]；范围比候选框还小（high < low）时取 low，保证左上角可见。
fn clamp(value: f64, low: f64, high: f64) -> f64 {
    value.min(high).max(low)
}

/// 候选框允许摆放的范围（3.3 节）：锚点所在显示器（在所有显示器之外时取最近的）的工作区；
/// 客户端盖满整个显示器时任务栏或程序坞不可见，用显示器的全部范围。没有显示器时返回 `None`。
pub fn candidate_area(anchor: ScreenPoint, window: ScreenRect, screens: &[ScreenInfo]) -> Option<ScreenRect> {
    let screen = nearest_screen(screens, anchor)?;
    let frame = screen.frame;
    let covers = window.min_x() <= frame.min_x() + COVER_TOLERANCE
        && window.min_y() <= frame.min_y() + COVER_TOLERANCE
        && window.max_x() >= frame.max_x() - COVER_TOLERANCE
        && window.max_y() >= frame.max_y() - COVER_TOLERANCE;
    Some(if covers { frame } else { screen.visible_frame })
}

/// 键盘布局的语言（LANGID）是否要用输入法组字：主语言是中文、日文或韩文（3.4 节，Windows）。
pub fn uses_ime(lang_id: u16) -> bool {
    // LANGID 的低 10 位是主语言，高位是地区（简体、繁体等），只看主语言。
    matches!(lang_id & 0x3FF, 0x04 | 0x11 | 0x12)
}
