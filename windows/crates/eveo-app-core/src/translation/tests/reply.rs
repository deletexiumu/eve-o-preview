// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的控制器用例（docs/design-reply-translation.md 第 10 节）：提交、取消、旧代次的结果、自动复制、
// 缓存的预填、失败不改队列状态，另加接口与 Key 的解析、回复语言的选取、关掉功能、输入条的内容与日志。
// 假的模型服务（上级模块的 FakeServer）见到「原文：」时按回复的格式答：text 是「RU:原文」，back 是「BACK:原文」
// （系统提示没要 back 时不给）。
// 剪贴板是假的：记下放进去的文字，可以让它像被别的程序占着一样失败。

use eveo_core::model::{TranslationProviderId, TranslationTarget};
use eveo_core::overlay::{OverlayReplyCard, OverlaySpanStyle};
use eveo_core::translation::reply::ReplyState;
use eveo_core::translation::{EndpointIssue, Failure, Phase, TranslationStatus};
use serde_json::Value;

use super::{ACTIVE, Harness, NOW, context, harness, message};
use crate::translation::reply::set_reply_target;

/// 回复请求的答复：用户消息里有「原文：」时取出原文，答 `{"text": "RU:原文", "back": "BACK:原文"}`；
/// 系统提示没有要 back（关了核对行）时只答 text。不是回复请求时为 None，由上级模块按一批消息答。
pub(super) fn answer(body: &[u8]) -> Option<Vec<u8>> {
    let request: Value = serde_json::from_slice(body).ok()?;
    let user = request["messages"][1]["content"].as_str()?;
    let source = user.split("原文：\n").nth(1)?;
    let text = serde_json::from_str::<Value>(source).ok()?["text"]
        .as_str()?
        .to_owned();
    let wants_back = request["messages"][0]["content"]
        .as_str()
        .is_some_and(|system| system.contains("\"back\""));
    let content = if wants_back {
        serde_json::json!({"text": format!("RU:{text}"), "back": format!("BACK:{text}")})
    } else {
        serde_json::json!({"text": format!("RU:{text}")})
    }
    .to_string();
    serde_json::to_vec(&serde_json::json!({
        "choices": [{"message": {"content": content}, "finish_reason": "stop"}]
    }))
    .ok()
}

impl Harness {
    /// 打开编辑、写入草稿并提交。
    fn submit(&mut self, text: &str) {
        self.controller.begin_reply(None);
        self.controller.reply_draft_changed(text);
        self.controller.submit_reply(NOW);
    }

    /// 等回复不再在途。
    fn settle_reply(&mut self) {
        self.settle(NOW, |c| !c.reply_state().is_translating());
    }

    /// 假剪贴板收到的文字。
    fn clipboard(&self) -> Vec<String> {
        self.copied.lock().unwrap().clone()
    }

    /// 等假服务收到 count 个请求，再等一会儿让答复回到通道，然后 tick 一次；3 秒内收不到时用例失败。
    fn wait_requests(&mut self, count: usize) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while self.server.request_count() < count {
            assert!(std::time::Instant::now() < deadline, "3 秒内没有等到请求");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        self.controller.tick(NOW);
    }

    /// 最后一个请求的系统提示与用户消息。
    fn last_prompt(&self) -> (String, String) {
        let request = self.server.requests().pop().expect("有请求");
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let text = |i: usize| body["messages"][i]["content"].as_str().unwrap().to_owned();
        (text(0), text(1))
    }
}

/// 回复的结果（Done 时）。
fn done_text(h: &Harness) -> Option<(String, Option<String>, bool)> {
    match h.controller.reply_state() {
        ReplyState::Done(result) => Some((result.text.clone(), result.back.clone(), result.is_copied)),
        _ => None,
    }
}

// MARK: 提交与结果

/// 提交：状态变 Translating，输入条显示原文与「翻译中…」；答复到达后是 Done，自动复制，草稿清空，
/// autoCopy 与 returnToGame 都打开时收起编辑并要求把焦点还给游戏。日志不含原文与译文。
#[test]
fn submit_translates_and_copies() {
    let mut h = harness("reply-submit", None);
    h.controller.update(context(), NOW);
    h.server.set_hold(true);
    h.submit("  门口有轻拦  ");
    assert_eq!(
        h.controller.reply_state(),
        &ReplyState::Translating {
            source: "门口有轻拦".to_owned()
        }
    );
    // 在途时：输入条显示原文，卡片是「翻译中…」，没有主按钮。
    let bar = h.controller.content(NOW).reply.expect("有输入条");
    assert_eq!(bar.draft, "门口有轻拦");
    assert!(bar.is_editing);
    assert!(matches!(bar.card, Some(OverlayReplyCard::Pending(_))));
    // 在途时再提交什么也不做（编辑框只读）。
    h.controller.submit_reply(NOW);
    h.server.set_hold(false);
    h.settle_reply();
    assert_eq!(h.server.request_count(), 1);
    assert_eq!(
        done_text(&h),
        Some((
            "RU:门口有轻拦".to_owned(),
            Some("BACK:门口有轻拦".to_owned()),
            true
        ))
    );
    assert_eq!(h.clipboard(), ["RU:门口有轻拦"]);
    assert_eq!(h.controller.reply_draft(), "");
    assert!(!h.controller.reply_is_editing());
    assert!(h.controller.take_reply_return_focus());
    assert!(!h.controller.take_reply_return_focus(), "标志只取一次");
    // 用户消息里有原文与行话「轻拦 → dictor」；没有可用的语言时回复语言是英文。
    let (system, user) = h.last_prompt();
    assert!(system.contains("翻译成English"));
    assert!(user.contains("- 轻拦 → dictor"));
    assert!(user.contains(r#"{"text":"门口有轻拦"}"#));
    // 卡片：假服务原样回写原文（没有 dictor），整句是译文；核对行带前缀；按钮是「已复制」。
    let bar = h.controller.content(NOW).reply.expect("有输入条");
    let Some(OverlayReplyCard::Result {
        spans,
        back,
        is_copied,
        button,
    }) = bar.card
    else {
        panic!("应是结果卡片");
    };
    assert_eq!(spans[0].style, OverlaySpanStyle::Translated);
    assert_eq!(back.as_deref(), Some("Check: BACK:门口有轻拦"));
    assert!(is_copied);
    assert_eq!(button, "Copied ✓");
    // 日志只有候选术语的个数与耗时。
    let log = h.controller.take_log_lines().join("\n");
    assert!(log.contains("回复翻译：发送，候选术语 1 个"));
    assert!(log.contains("回复翻译：收到，耗时"));
    assert!(!log.contains("轻拦") && !log.contains("RU:"));
}

/// 草稿去掉首尾空白后为空时不提交；关掉核对行时提示词不要 back，卡片也不显示核对行。
#[test]
fn empty_draft_and_back_check_off() {
    let mut h = harness("reply-empty", None);
    let mut ctx = context();
    ctx.profile.translation.reply.show_back_check = false;
    h.controller.update(ctx, NOW);
    h.submit("   \n ");
    assert!(h.controller.reply_state().is_idle());
    assert_eq!(h.server.request_count(), 0);
    h.submit("hello");
    h.settle_reply();
    let (system, _) = h.last_prompt();
    assert!(system.ends_with(r#"只输出一个 JSON 对象：{"text": "译文"}，不输出其他文字。"#));
    let bar = h.controller.content(NOW).reply.unwrap();
    assert!(matches!(
        bar.card,
        Some(OverlayReplyCard::Result { back: None, .. })
    ));
    // 没有核对时缓存里存的是原文：回显直接是 Done，译文就是用户写的那句话，不再请求。
    assert_eq!(h.controller.cache_count(), 1);
    h.controller
        .ingest(vec![message(ACTIVE, "RU:hello", NOW + 5.0, false)], NOW + 5.0);
    assert_eq!(
        h.phases(),
        vec![Phase::Done {
            text: "hello".to_owned(),
            source_language: Some("en".to_owned()),
        }]
    );
    h.controller.tick(NOW + 7.0);
    assert_eq!(h.server.request_count(), 1);
}

/// autoCopy 关着：结果不进剪贴板，编辑不收起；点「复制」才放进去，按钮变成「已复制」。
/// 剪贴板被占着时自动复制失败：留在编辑里，不要求还焦点。
#[test]
fn manual_copy_and_busy_clipboard() {
    let mut h = harness("reply-copy", None);
    let mut ctx = context();
    ctx.profile.translation.reply.auto_copy = false;
    h.controller.update(ctx, NOW);
    h.submit("one");
    h.settle_reply();
    assert_eq!(done_text(&h).map(|d| d.2), Some(false));
    assert!(h.clipboard().is_empty());
    assert!(h.controller.reply_is_editing());
    assert!(!h.controller.take_reply_return_focus());
    h.controller.copy_reply();
    assert_eq!(h.clipboard(), ["RU:one"]);
    assert_eq!(done_text(&h).map(|d| d.2), Some(true));
    // 打开自动复制，但剪贴板被占着：Done 但没复制，编辑窗口留着。
    h.controller.update(context(), NOW);
    *h.clipboard_busy.lock().unwrap() = true;
    h.submit("two");
    h.settle_reply();
    assert_eq!(done_text(&h).map(|d| d.2), Some(false));
    assert!(h.controller.reply_is_editing());
    assert!(!h.controller.take_reply_return_focus());
}

// MARK: 取消与代次

/// 在途时 Esc：取消请求，回到编辑（Idle，草稿保留，编辑不收起）；答复到了也不显示、不进剪贴板。
/// 不在途时 Esc：收起编辑并要求还焦点。
#[test]
fn cancel_while_translating() {
    let mut h = harness("reply-cancel", None);
    h.controller.update(context(), NOW);
    h.server.set_hold(true);
    h.submit("wait");
    h.controller.cancel_reply();
    assert!(h.controller.reply_state().is_idle());
    assert_eq!(h.controller.reply_draft(), "wait");
    assert!(h.controller.reply_is_editing());
    assert!(!h.controller.take_reply_return_focus());
    h.server.set_hold(false);
    // 等请求到达服务并答完：之后再 tick，状态仍是 Idle。
    h.wait_requests(1);
    assert!(h.controller.reply_state().is_idle());
    assert!(h.clipboard().is_empty());
    h.controller.cancel_reply();
    assert!(!h.controller.reply_is_editing());
    assert!(h.controller.take_reply_return_focus());
}

/// 旧代次的答复丢掉：在途时点「×」后再提交另一句，两个答复都到了，卡片只显示后一句。
#[test]
fn stale_generation_is_dropped() {
    let mut h = harness("reply-stale", None);
    h.controller.update(context(), NOW);
    h.server.set_hold(true);
    h.submit("first");
    h.controller.dismiss_reply();
    assert!(h.controller.reply_state().is_idle());
    h.submit("second");
    h.server.set_hold(false);
    h.settle_reply();
    // 两句都发出去了，但只有后一句成了结果、进了剪贴板。
    h.wait_requests(2);
    assert_eq!(done_text(&h).map(|d| d.0), Some("RU:second".to_owned()));
    assert_eq!(h.clipboard(), ["RU:second"]);
}

/// 关掉功能时取消在途的请求，卡片回到 Idle，编辑收起；答复回来也不显示。
#[test]
fn disabling_cancels_reply() {
    let mut h = harness("reply-disable", None);
    h.controller.update(context(), NOW);
    h.server.set_hold(true);
    h.submit("bye");
    let mut off = context();
    off.profile.translation.enabled = false;
    h.controller.update(off, NOW);
    assert!(h.controller.reply_state().is_idle());
    assert!(!h.controller.reply_is_editing());
    h.server.set_hold(false);
    h.wait_requests(1);
    assert!(h.controller.reply_state().is_idle());
    // 功能关着时开始编辑也不生效。
    h.controller.begin_reply(None);
    assert!(!h.controller.reply_is_editing());
}

// MARK: 失败

/// 失败：卡片是「没译出来：原因」与「重试」，编辑与剪贴板不动，翻译队列的状态不变；重试用同一句原文。
#[test]
fn failure_keeps_queue_state_and_retries() {
    let mut h = harness("reply-fail", None);
    h.controller.update(context(), NOW);
    h.server.push_status(401);
    h.submit("try");
    h.settle_reply();
    assert!(matches!(
        h.controller.reply_state(),
        ReplyState::Failed { source, failure: Failure::Unauthorized(401) } if source == "try"
    ));
    assert_eq!(h.controller.status(), &TranslationStatus::Idle);
    assert!(h.controller.reply_is_editing());
    assert!(h.clipboard().is_empty());
    let bar = h.controller.content(NOW).reply.unwrap();
    let Some(OverlayReplyCard::Failure { text, button }) = bar.card else {
        panic!("应是失败卡片");
    };
    assert!(text.starts_with("Couldn't translate: "));
    assert_eq!(button, "Retry");
    assert!(
        h.controller
            .take_log_lines()
            .join("\n")
            .contains("回复翻译失败：unauthorized(401)")
    );
    // 点卡片文字：原文回到草稿；重试：同一句再发一次，这次成功。
    h.controller.edit_reply_result();
    assert_eq!(h.controller.reply_draft(), "try");
    h.controller.retry_reply(NOW);
    h.settle_reply();
    assert_eq!(done_text(&h).map(|d| d.0), Some("RU:try".to_owned()));
}

/// 失败后改了草稿再点「重试」：重发的是失败的那一句，成功后改过的草稿保留，不被清空。
#[test]
fn retry_keeps_edited_draft() {
    let mut h = harness("reply-retry-draft", None);
    h.controller.update(context(), NOW);
    h.server.push_status(401);
    h.submit("first");
    h.settle_reply();
    h.controller.reply_draft_changed("second");
    h.controller.retry_reply(NOW);
    h.settle_reply();
    assert_eq!(done_text(&h).map(|d| d.0), Some("RU:first".to_owned()));
    assert_eq!(h.controller.reply_draft(), "second");
}

/// 接口设置不能用、要 Key 而没有 Key：直接是 Failed，不发请求，也不改队列。
/// 之后用户在凭据管理器里补了 Key：下一次提交读一次 Key 并发出。
#[test]
fn endpoint_and_key_failures() {
    let mut h = harness("reply-key", None);
    let mut custom = context();
    custom.general.translation_endpoint.provider = TranslationProviderId::Custom;
    h.controller.update(custom, NOW);
    h.submit("x");
    assert!(matches!(
        h.controller.reply_state(),
        ReplyState::Failed {
            failure: Failure::NotConfigured(EndpointIssue::MissingBaseUrl),
            ..
        }
    ));
    let mut deepseek = context();
    deepseek.general.translation_endpoint.provider = TranslationProviderId::DeepSeek;
    h.controller.update(deepseek, NOW);
    h.controller.submit_reply(NOW);
    assert!(matches!(
        h.controller.reply_state(),
        ReplyState::Failed {
            failure: Failure::MissingKey,
            ..
        }
    ));
    assert_eq!(h.server.request_count(), 0);
    // Key 是用户在别处加进凭据管理器的；内存里还没有，提交时读一次。
    h.secrets.values.lock().unwrap().insert(
        eveo_core::translation::providers::credential_account(TranslationProviderId::DeepSeek),
        "sk-test".to_owned(),
    );
    h.controller.retry_reply(NOW);
    h.settle_reply();
    assert_eq!(h.server.request_count(), 1);
    assert!(done_text(&h).is_some());
}

// MARK: 缓存与回复语言

/// 成功且有核对行：「译文 → 核对」存进译文缓存（目标语言是源语言，原文语言是回复语言）。
/// 用户发出这句话后，聊天日志里的回显直接命中缓存，不再请求。
#[test]
fn back_check_prefills_cache() {
    let mut h = harness("reply-cache", None);
    h.controller.update(context(), NOW);
    h.submit("home");
    h.settle_reply();
    assert_eq!(h.controller.cache_count(), 1);
    // 回显进入缓冲：直接是 Done，译文是核对行，原文语言是英文（自动规则的兜底）。
    h.controller
        .ingest(vec![message(ACTIVE, "RU:home", NOW + 5.0, false)], NOW + 5.0);
    assert_eq!(
        h.phases(),
        vec![Phase::Done {
            text: "BACK:home".to_owned(),
            source_language: Some("en".to_owned()),
        }]
    );
    h.controller.tick(NOW + 7.0);
    assert_eq!(h.server.request_count(), 1);
}

/// 核对行里的术语换回原文写法（5.7 节）：假服务把原文原样写进 back，其中的 dictor 是候选「轻拦 → dictor」的
/// 译文写法，换回「轻拦」；卡片与缓存用的都是换过的。
#[test]
fn back_check_restores_terms() {
    let mut h = harness("reply-restore", None);
    h.controller.update(context(), NOW);
    h.submit("轻拦 dictor");
    h.settle_reply();
    assert_eq!(done_text(&h).and_then(|d| d.1), Some("BACK:轻拦 轻拦".to_owned()));
    h.controller.ingest(
        vec![message(ACTIVE, "RU:轻拦 dictor", NOW + 5.0, false)],
        NOW + 5.0,
    );
    assert_eq!(
        h.phases(),
        vec![Phase::Done {
            text: "BACK:轻拦 轻拦".to_owned(),
            source_language: Some("en".to_owned()),
        }]
    );
}

/// 回复语言：最近消息里最多的语言；「回复这一条…」取那一行的语言；手动选的语言优先于最近的消息。
/// 语言菜单写出自动规则取到的语言与手动选的一项；输入条的按钮与占位文字随之变。
#[test]
fn reply_language_rules() {
    let mut h = harness("reply-target", None);
    h.controller.update(context(), NOW);
    // 两条外语消息翻译完，假服务报告的原文语言是 ru。
    h.controller.ingest(
        vec![
            message(ACTIVE, "privet", NOW, false),
            message(ACTIVE, "kak dela", NOW, false),
        ],
        NOW,
    );
    h.settle(NOW + 1.5, |c| {
        c.queue
            .items(ACTIVE)
            .iter()
            .all(|i| matches!(i.phase, Phase::Done { .. }))
    });
    let bar = h.controller.content(NOW).reply.unwrap();
    assert_eq!(bar.language_label, "→ RU");
    assert_eq!(bar.placeholder, "Type a message, Enter to translate into Русский");
    assert_eq!(h.controller.reply_language_menu().automatic, "ru");
    // 手动选德语：频道键是频道的名字，写进 reply.targets；按钮跟着变。
    let mut ctx = context();
    set_reply_target(&mut ctx.profile.translation, Some("de"));
    assert_eq!(
        ctx.profile
            .translation
            .reply
            .targets
            .get("name:rookie help")
            .map(String::as_str),
        Some("de")
    );
    h.controller.update(ctx.clone(), NOW);
    assert_eq!(h.controller.content(NOW).reply.unwrap().language_label, "→ DE");
    assert_eq!(h.controller.reply_language_menu().chosen.as_deref(), Some("de"));
    // 「回复这一条…」：那一行的语言（ru）优先于手动选的德语。
    let id = h.controller.queue.items(ACTIVE)[0].id;
    h.controller.begin_reply(Some(id));
    assert_eq!(h.controller.content(NOW).reply.unwrap().language_label, "→ RU");
    // 在语言菜单里选了一项：replyTo 清掉，仍在编辑，按钮立即回到菜单选的德语。
    h.controller.clear_reply_to();
    assert!(h.controller.reply_is_editing());
    assert_eq!(h.controller.content(NOW).reply.unwrap().language_label, "→ DE");
    // 收起编辑后 replyTo 也清掉；选回「自动」删掉这一项。
    h.controller.begin_reply(Some(id));
    assert_eq!(h.controller.content(NOW).reply.unwrap().language_label, "→ RU");
    h.controller.end_reply_editing();
    assert_eq!(h.controller.content(NOW).reply.unwrap().language_label, "→ DE");
    set_reply_target(&mut ctx.profile.translation, None);
    assert!(ctx.profile.translation.reply.targets.is_empty());
}

/// 输入条：showBar 关着且没有卡片、没在编辑时不画；开始编辑或有卡片时画。目标语言是英文时源语言也跟着变。
#[test]
fn reply_bar_visibility() {
    let mut h = harness("reply-bar", None);
    let mut ctx = context();
    ctx.profile.translation.reply.show_bar = false;
    ctx.profile.translation.target_language = TranslationTarget::En;
    h.controller.update(ctx, NOW);
    assert!(h.controller.content(NOW).reply.is_none());
    h.controller.begin_reply(None);
    let bar = h.controller.content(NOW).reply.expect("编辑时有输入条");
    assert!(bar.is_editing && bar.card.is_none());
    h.controller.reply_draft_changed("hi");
    h.controller.end_reply_editing();
    // 草稿还在，但 showBar 关着、没有卡片：不画。
    assert!(h.controller.content(NOW).reply.is_none());
    assert_eq!(h.controller.reply_draft(), "hi");
    // 源语言是英文：没有其他线索时回复语言仍是 en（第 4 条不排除与源语言相同）。
    h.controller.submit_reply(NOW);
    h.settle_reply();
    let (system, _) = h.last_prompt();
    assert!(system.contains("玩家用English写了一句"));
    assert!(h.controller.content(NOW).reply.is_some(), "有卡片时画");
}
