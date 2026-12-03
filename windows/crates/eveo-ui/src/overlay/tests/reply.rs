// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的输入条与卡片（docs/design-reply-translation.md 7.1～7.3 节）：数据的换算、点击的编号、
// 文字区域的位置，以及卡片出现时列表仍贴住底部。

use super::*;
use eveo_core::overlay::{OverlayReplyBar, OverlayReplyCard};

/// 一份翻译浮窗的内容，带输入条与给定的卡片。
fn translation(card: Option<OverlayReplyCard>, ids: impl IntoIterator<Item = u64>) -> OverlayContent {
    OverlayContent {
        reply: Some(OverlayReplyBar {
            placeholder: "Type a message, Enter to translate into Russian".to_owned(),
            language_label: "→ RU".to_owned(),
            draft: String::new(),
            is_editing: false,
            card,
        }),
        ..content("translation:Pilot Alpha", ids)
    }
}

/// 380×260 的宿主，显示 content 并画一帧。
fn host_with(content: &OverlayContent) -> host::OverlayHost {
    crate::screenshot::ensure_platform().expect("软件渲染平台");
    let mut host = host::OverlayHost::new(AppLanguage::En).expect("建宿主");
    host.resize(380, 260, 1.0);
    host.view().borrow_mut().set_content(content);
    host.render();
    host
}

/// 在 (x, y) 点一下左键。
fn click(host: &host::OverlayHost, x: f64, y: f64) {
    host.left_button(x, y, true);
    host.left_button(x, y, false);
}

/// 四种卡片换成 Slint 的数据：编号、文字、按钮与颜色标志。
#[test]
fn data_maps_cards() {
    assert!(!crate::overlay::reply::data(None).shown, "预警浮窗没有输入条");
    let bar = |card| OverlayReplyBar {
        placeholder: "p".to_owned(),
        language_label: "→ RU".to_owned(),
        draft: "门口有轻拦".to_owned(),
        is_editing: true,
        card,
    };
    let idle = crate::overlay::reply::data(Some(&bar(None)));
    assert!(idle.shown && idle.editing && !idle.translating);
    assert_eq!((idle.card, idle.draft.as_str()), (0, "门口有轻拦"));

    let pending = crate::overlay::reply::data(Some(&bar(Some(OverlayReplyCard::Pending(
        "Translating…".to_owned(),
    )))));
    assert_eq!((pending.card, pending.card_plain.as_str()), (1, "Translating…"));
    assert!(pending.translating && pending.card_button.is_empty());

    let result = crate::overlay::reply::data(Some(&bar(Some(OverlayReplyCard::Result {
        spans: vec![
            plain("у ворот "),
            OverlaySpan::new("dictor", OverlaySpanStyle::Slang),
        ],
        back: Some("Check: dictor at the gate".to_owned()),
        button: "Copied ✓".to_owned(),
        is_copied: true,
    }))));
    assert_eq!(result.card, 2);
    assert_eq!(raw(&result.card_rich), "у ворот dictor");
    assert_eq!(result.card_back, "Check: dictor at the gate");
    assert!(result.copied && result.card_button == "Copied ✓");

    let failure = crate::overlay::reply::data(Some(&bar(Some(OverlayReplyCard::Failure {
        text: "Couldn't translate: timeout".to_owned(),
        button: "Retry".to_owned(),
    }))));
    assert_eq!((failure.card, failure.card_button.as_str()), (3, "Retry"));
    assert!(!failure.copied);
}

/// Slint 的点击编号换成动作；不认识的编号忽略。
#[test]
fn click_codes() {
    let all: Vec<_> = (0..6).map(ReplyClick::from_code).collect();
    assert_eq!(
        all,
        [
            Some(ReplyClick::TextArea),
            Some(ReplyClick::Language),
            Some(ReplyClick::Primary),
            Some(ReplyClick::Dismiss),
            Some(ReplyClick::CardText),
            None
        ]
    );
}

/// 文字区域在浮窗底部、语言按钮左侧；点文字区域与语言按钮各报一次，取走后清空。预警浮窗没有文字区域。
#[test]
fn host_bar_area_and_clicks() {
    let intel = host_with(&content("intel:Pilot Alpha", 1..=3));
    assert_eq!(intel.reply_text_area(), None);

    let host = host_with(&translation(None, 1..=3));
    let (x, y, width, height) = host.reply_text_area().expect("有输入条");
    // 左内边距 8 加 1 的边线；底部内边距 6，输入条高 f + 14 = 26，文字区域在边线以内。
    assert_eq!((x, y, height), (9, 260 - 6 - 26 + 1, 24));
    assert!((200..330).contains(&width), "文字区域宽 {width}");
    click(&host, f64::from(x + 20), f64::from(y + 10));
    // 语言按钮在文字区域右侧。
    click(&host, f64::from(x + width + 20), f64::from(y + 10));
    assert_eq!(
        host.take_reply_clicks(),
        [ReplyClick::TextArea, ReplyClick::Language]
    );
    assert!(host.take_reply_clicks().is_empty());
}

/// 卡片的「×」与文字：翻译中的卡片只有一行说明与「×」。
#[test]
fn host_card_clicks() {
    let host = host_with(&translation(
        Some(OverlayReplyCard::Pending("Translating…".to_owned())),
        1..=3,
    ));
    let (_, bar_top, _, _) = host.reply_text_area().expect("有输入条");
    // 卡片底边在输入条上方 3；「×」在卡片右上角，距右边 6 + 6 的内边距。
    click(&host, 20.0, f64::from(bar_top - 12));
    click(&host, 380.0 - 6.0 - 6.0 - 8.0, f64::from(bar_top - 1 - 3 - 5 - 8));
    assert_eq!(
        host.take_reply_clicks(),
        [ReplyClick::CardText, ReplyClick::Dismiss]
    );
}

/// 卡片出现让列表变矮：贴底时仍停在底部；不贴底时滚动位置留在有效范围里。
#[test]
fn card_keeps_list_pinned() {
    let mut host = host_with(&translation(None, 1..=40));
    let at_bottom = |host: &host::OverlayHost| {
        let view = host.view().borrow();
        let window = view.window();
        (window.get_content_y() - (window.get_visible_height() - window.get_content_height())).abs() < 0.5
    };
    assert!(at_bottom(&host));
    let card = OverlayReplyCard::Failure {
        text: "Couldn't translate: timeout".to_owned(),
        button: "Retry".to_owned(),
    };
    host.view()
        .borrow_mut()
        .set_content(&translation(Some(card.clone()), 1..=40));
    host.render();
    assert!(at_bottom(&host), "卡片出现后仍贴底");

    // 往上翻离开底部，再关掉卡片：位置不越界。
    host.wheel(100.0, 100.0, 360);
    assert!(!host.view().borrow().scroll_state().is_pinned_to_bottom);
    host.view().borrow_mut().set_content(&translation(None, 1..=40));
    host.render();
    let view = host.view().borrow();
    let window = view.window();
    let lowest = window.get_visible_height() - window.get_content_height();
    assert!((lowest..=0.0).contains(&window.get_content_y()));
}
