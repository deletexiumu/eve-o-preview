// SPDX-License-Identifier: GPL-3.0-or-later
//
// 候选框的锚点（docs/design-ime-follow.md 3.1 节、3.2 节）：用户在客户端里最后一次左键单击的位置。
// EVE 不提供真正的输入光标，而用户打字前通常先点一下输入框，所以单击的位置就是输入框的位置。
// 拖动（转视角、框选、拖窗口）不算单击，否则转一次视角候选框就跑到太空里去了。
// 锚点存成相对窗口左上角的偏移，窗口移动后仍然有效；窗口缩放后界面会重排，旧偏移作废。

//! 单击的判定与锚点的取用。

use std::collections::HashMap;

use crate::geometry::{ScreenPoint, ScreenRect, ScreenSize};
use crate::model::WindowId;

/// 按下与松开之间横向或纵向移动超过这么多（逻辑像素）就是拖动。
pub const DRAG_THRESHOLD: f64 = 6.0;
/// 窗口宽、高相差不超过这么多时算没有缩放过。
const SIZE_TOLERANCE: f64 = 1.0;

/// 一个锚点。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Anchor {
    /// 相对窗口矩形左上角的偏移。
    offset: ScreenPoint,
    /// 记下时窗口矩形的尺寸。
    size: ScreenSize,
}

impl Anchor {
    /// 窗口现在是 `rect` 时锚点的屏幕位置；尺寸变过时返回 `None`。
    fn position(&self, rect: ScreenRect) -> Option<ScreenPoint> {
        let same = (self.size.width - rect.width).abs() <= SIZE_TOLERANCE
            && (self.size.height - rect.height).abs() <= SIZE_TOLERANCE;
        same.then(|| ScreenPoint::new(rect.x + self.offset.x, rect.y + self.offset.y))
    }
}

/// 各客户端的锚点，与还没松开的一次按下。
#[derive(Debug, Default)]
pub struct ImeAnchorBook {
    /// 左键按下的位置；松开或取消后清空。
    pressed: Option<ScreenPoint>,
    /// 每个客户端窗口自己的锚点。
    anchors: HashMap<WindowId, Anchor>,
    /// 最近一次记下的锚点，不论哪个客户端；没有自己的锚点时借用它。
    latest: Option<Anchor>,
}

impl ImeAnchorBook {
    /// 左键按下。
    pub fn press(&mut self, point: ScreenPoint) {
        self.pressed = Some(point);
    }

    /// 放弃这次按下：松开时指针不在客户端上。
    pub fn cancel(&mut self) {
        self.pressed = None;
    }

    /// 左键在客户端 `window` 上松开。`rect` 是窗口此刻的矩形，`scale` 是显示器缩放（macOS 恒为 1）。
    ///
    /// 是单击时把按下的位置记为锚点并返回 true；是拖动、按下或松开的位置在矩形外、没有配对的按下时返回 false。
    pub fn release(&mut self, point: ScreenPoint, window: WindowId, rect: ScreenRect, scale: f64) -> bool {
        // 不论结果如何，这次按下都已用掉。
        let Some(pressed) = self.pressed.take() else {
            return false;
        };
        if !rect.contains(pressed) || !rect.contains(point) {
            return false;
        }
        let threshold = DRAG_THRESHOLD * scale;
        if (point.x - pressed.x).abs() > threshold || (point.y - pressed.y).abs() > threshold {
            return false;
        }
        let anchor = Anchor {
            offset: ScreenPoint::new(pressed.x - rect.x, pressed.y - rect.y),
            size: rect.size(),
        };
        self.anchors.insert(window, anchor);
        self.latest = Some(anchor);
        true
    }

    /// 客户端 `window` 现在在 `rect` 时，候选框应跟随的位置。
    ///
    /// 先用它自己的锚点；没有或窗口缩放过时，借用最近一次在同样大小的客户端里记下的锚点
    /// （多开时各客户端的界面布局通常相同）；都没有时返回 `None`，候选框不动。
    pub fn resolve(&self, window: WindowId, rect: ScreenRect) -> Option<ScreenPoint> {
        self.anchors
            .get(&window)
            .and_then(|anchor| anchor.position(rect))
            .or_else(|| self.latest.and_then(|anchor| anchor.position(rect)))
    }

    /// 只留下仍在线的客户端的锚点。「最近一次」不受影响，客户端重开后还能用上。
    pub fn retain(&mut self, online: impl Fn(WindowId) -> bool) {
        self.anchors.retain(|&window, _| online(window));
    }
}
