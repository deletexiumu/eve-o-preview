// SPDX-License-Identifier: GPL-3.0-or-later
//
// 翻译浮窗底部的回复输入条与结果卡片（docs/design-reply-translation.md 7.1～7.3 节）：把 Core 的 OverlayReplyBar
// 换成 ui/overlay_reply.slint 的 OverlayReplyData，并把 Slint 报的点击编号换成 ReplyClick。
//
// - 面板不知道回复翻译的规则：点了哪里只记下来，由应用层取走后交给控制器（7.3 节）。
// - 输入条文字区域的位置与尺寸由 Slint 按布局算出，应用层读它摆放原生编辑窗口（ReplyTextArea）。

//! 回复翻译的输入条与卡片。

use eveo_core::overlay::{OverlayReplyBar, OverlayReplyCard};

use super::styled;
use crate::{OverlayReplyData, OverlayWindow};

/// 用户点了回复翻译的哪一处（7.3 节）。编号与 overlay_reply.slint 的 clicked(动作) 相同。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyClick {
    /// 输入条的文字区域：开始编辑。
    TextArea,
    /// 语言按钮：弹语言菜单。
    Language,
    /// 卡片的主按钮：复制或重试。
    Primary,
    /// 卡片的「×」：关闭卡片。
    Dismiss,
    /// 卡片的文字：把原文放回编辑窗口。
    CardText,
}

impl ReplyClick {
    /// Slint 报的编号 → 动作；不认识的编号忽略。
    pub fn from_code(code: i32) -> Option<Self> {
        Some(match code {
            0 => Self::TextArea,
            1 => Self::Language,
            2 => Self::Primary,
            3 => Self::Dismiss,
            4 => Self::CardText,
            _ => return None,
        })
    }
}

/// 输入条文字区域相对浮窗左上角的位置与尺寸，单位是逻辑像素（乘浮窗的缩放比例得到物理像素）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ReplyTextArea {
    /// 左边。
    pub x: f32,
    /// 上边。
    pub y: f32,
    /// 宽。
    pub width: f32,
    /// 高。
    pub height: f32,
}

/// 读窗口当前的文字区域。没有输入条时高度是 0。
pub fn text_area(window: &OverlayWindow) -> ReplyTextArea {
    ReplyTextArea {
        x: window.get_reply_text_x(),
        y: window.get_reply_text_y(),
        width: window.get_reply_text_width(),
        height: window.get_reply_text_height(),
    }
}

/// Core 的输入条 → Slint 的数据。None（预警浮窗、或翻译浮窗关了输入条）时 shown 为假，其余字段不用。
pub fn data(bar: Option<&OverlayReplyBar>) -> OverlayReplyData {
    let Some(bar) = bar else {
        return OverlayReplyData::default();
    };
    let mut data = OverlayReplyData {
        shown: true,
        placeholder: bar.placeholder.as_str().into(),
        language_label: bar.language_label.as_str().into(),
        draft: bar.draft.as_str().into(),
        editing: bar.is_editing,
        ..OverlayReplyData::default()
    };
    match &bar.card {
        None => {}
        // 翻译中：输入条里的原文用暗色，卡片只有说明与「×」。
        Some(OverlayReplyCard::Pending(text)) => {
            data.card = 1;
            data.translating = true;
            data.card_plain = text.as_str().into();
        }
        Some(OverlayReplyCard::Result {
            spans,
            back,
            button,
            is_copied,
        }) => {
            data.card = 2;
            // 译文按浮窗的样式表上色（术语用译文色，行话用 #FFD166），解析失败时退回纯文本。
            data.card_rich = styled(spans);
            data.card_back = back.as_deref().unwrap_or("").into();
            data.card_button = button.as_str().into();
            data.copied = *is_copied;
        }
        Some(OverlayReplyCard::Failure { text, button }) => {
            data.card = 3;
            data.card_plain = text.as_str().into();
            data.card_button = button.as_str().into();
        }
    }
    data
}
