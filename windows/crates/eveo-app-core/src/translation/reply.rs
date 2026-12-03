// SPDX-License-Identifier: GPL-3.0-or-later
//
// 翻译控制器的回复翻译部分，对应 macOS 的 TranslationController+Reply.swift
// （docs/design-reply-translation.md 6.1、6.2 节与 7.1 节）。用户在翻译浮窗底部的输入条里写自己的语言，
// 这里把它译成频道里对方的语言，放进剪贴板；粘贴与发送由用户在游戏里做（1 节 R2）。
//
// - 状态：ReplyState（Idle、Translating、Done、Failed）之外另有草稿 draft 与 is_editing（编辑窗口开着），
//   以及 replyTo（「回复这一条…」那条消息的原文语言）。都放在 ReplySession 里，由翻译控制器持有。
// - 请求：不进翻译队列（R4），同一时刻至多一条在途。每次提交代次加 1，旧代次的答复直接丢掉；
//   取消、关掉功能、停止时丢掉在途请求的记录。发送用控制器现有的后台线程与通道（dispatch / tick），
//   答复在 send.rs 的 finish 里分到 finish_reply。
// - 接口与 Key：规则同正向翻译的 pump，但不改队列的状态；内存里没有这个预设的 Key 时允许读一次凭据管理器
//   （Windows 的凭据管理器读取不弹窗）。读到 Key、而队列正因缺 Key 暂停时顺带解除暂停，与「测试」相同。
// - 回复语言：target::resolve（3.2 节），recent 取活动角色在缓冲里阶段是 Done 的消息的原文语言，旧的在前。
//   候选术语：terms::candidates（5.4 节）。提示词与答复：reply::prompt（4 节）。
// - 结果：成功时 autoCopy 打开就放进剪贴板（剪贴板由应用层注入，测试里是假的）；把「译文 → 核对」存进译文缓存
//   （没有核对行时存「译文 → 原文」；目标语言是源语言，原文语言是回复语言），用户发出这句话后，日志里的回显
//   直接命中缓存。草稿去首尾空白后仍是这次请求的原文时才清空。
//   失败只改回复的状态，不改队列（6.2 节）。
// - 浮窗：reply_bar 按 7.1 节拼好 OverlayReplyBar（文字用 eveo-l10n 的 reply_* 键），面板不知道这些规则。
// - 日志只写「回复翻译：发送，候选术语 N 个」「收到，耗时 X 毫秒」与失败的种类，不写原文、译文与语言。
//
// 与 macOS 的差别：Windows 的控制器不持有配置，setReplyTarget 换成纯函数 set_reply_target，由应用层改配置副本后
// 交给协调器；编辑窗口收起时要不要把焦点还给游戏，由 take_reply_return_focus 告诉应用层（8 节）。

//! 翻译控制器：回复翻译。

use eveo_core::model::{AppLanguage, TranslationSettings};
use eveo_core::overlay::{OverlayReplyBar, OverlayReplyCard};
use eveo_core::static_data::glossary::GlossaryMatcher;
use eveo_core::support::StringEnum;
use eveo_core::translation::reply::target::{channel_key, chip_label, display_name, resolve};
use eveo_core::translation::reply::{ReplyAnswer, ReplyResult, ReplyState, ReplyTerm, prompt, terms};
use eveo_core::translation::{
    ApiKind, Failure, HttpResponse, Phase, TranslatedText, TranslationStatus, TransportError, providers, wire,
};

use super::settings::uses_key;
use super::text::{failure_log_name, failure_text};
use super::{Purpose, TranslationController};

/// 把文字放进剪贴板，成功时返回真。应用层用 Win32 剪贴板实现，测试里换成记下文字的假实现。
/// 只在主线程上调用；要求 Send 只是为了让控制器整体仍可在线程间移动（与 SecretStore 相同）。
pub type ReplyClipboard = Box<dyn Fn(&str) -> bool + Send>;

/// 回复翻译的会话状态（6.1 节）。只在翻译控制器里用。
#[derive(Debug, Default)]
pub(super) struct ReplySession {
    /// 卡片的状态。
    pub(super) state: ReplyState,
    /// 编辑窗口里的文字；取消编辑时保留，译成功且仍是提交的那句话时清空。
    pub(super) draft: String,
    /// 编辑窗口是否开着。
    pub(super) is_editing: bool,
    /// 「回复这一条…」那条消息的原文语言；没有时为 None。只在本次编辑内有效。
    pub(super) reply_to: Option<String>,
    /// 请求的代次：每次提交、取消、关掉功能时加 1，代次不同的答复丢掉。
    pub(super) generation: u64,
    /// 在途请求的序号；没有在途请求时为 None。取消时按它丢掉记录。
    pub(super) serial: Option<u64>,
    /// 编辑窗口因 cancelReply 或成功后的 returnToGame 收起：应用层要把焦点还给编辑前的前台窗口（8 节）。
    pub(super) return_focus: bool,
}

/// 一条在途的回复请求（Purpose::Reply 的内容），答复回来时据此判断代次、拼结果与存缓存。
#[derive(Debug)]
pub(super) struct ReplyRequest {
    /// 发出时的代次。
    generation: u64,
    /// 原文（去掉首尾空白，即 ReplyResult.source）。
    source: String,
    /// 回复语言的代码。
    target: String,
    /// 源语言（用户写的语言），核对行按它存进译文缓存。
    source_language: AppLanguage,
    /// 候选术语，译文标色用。
    terms: Vec<ReplyTerm>,
}

/// 语言菜单要的数据（7.4 节）：第一项「自动（…）」与当前生效的一项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyLanguageMenu {
    /// 自动规则取到的语言代码（不看手动选的那一项），菜单第一项写它的名字。
    pub automatic: String,
    /// 用户为当前频道手动选的语言代码；选的是「自动」时为 None。
    pub chosen: Option<String>,
}

/// 写 `reply.targets[频道键]`（6.2 节的 setReplyTarget）：code 为 None 表示「自动」，删掉这一项。
/// 频道键按翻译频道算（target::channel_key）。只改传进来的设置，由调用方交给协调器校验与保存。
pub fn set_reply_target(settings: &mut TranslationSettings, code: Option<&str>) {
    let key = channel_key(&settings.channels);
    match code {
        Some(code) => {
            settings.reply.targets.insert(key, code.to_owned());
        }
        None => {
            settings.reply.targets.remove(&key);
        }
    }
}

impl TranslationController {
    // MARK: 状态

    /// 回复的状态（卡片）。
    pub fn reply_state(&self) -> &ReplyState {
        &self.reply.state
    }

    /// 编辑窗口是否应开着。
    pub fn reply_is_editing(&self) -> bool {
        self.reply.is_editing
    }

    /// 编辑窗口里的文字（显示编辑窗口时作为初始文字）。
    pub fn reply_draft(&self) -> &str {
        &self.reply.draft
    }

    /// 取走「收起编辑窗口后把焦点还给游戏」的标志（cancelReply 或成功后的 returnToGame 设它，8 节）。
    pub fn take_reply_return_focus(&mut self) -> bool {
        std::mem::take(&mut self.reply.return_focus)
    }

    /// 语言菜单的数据：自动规则取到的语言与手动选的那一项。
    pub fn reply_language_menu(&self) -> ReplyLanguageMenu {
        let settings = self.settings();
        let source = self.reply_source_language();
        let recent = self.recent_languages();
        // 「自动」一项写的是选了它之后会取到的语言：不看手动选择，也不看「回复这一条…」记下的语言
        // （选中菜单的任何一项都会清掉它）。
        let automatic = resolve(source.raw(), None, None, &recent);
        ReplyLanguageMenu {
            automatic,
            chosen: settings
                .reply
                .targets
                .get(&channel_key(&settings.channels))
                .cloned(),
        }
    }

    // MARK: 接口（6.2 节）

    /// 开始编辑：line_id 是「回复这一条…」那一行的编号（None 是点了输入条或按了热键）。
    /// 记下那条消息的原文语言；已有的 Done 或 Failed 卡片保留，直到提交。
    pub fn begin_reply(&mut self, line_id: Option<u64>) {
        if !self.is_enabled() {
            return;
        }
        self.reply.reply_to = line_id.and_then(|id| self.line_language(id));
        self.reply.is_editing = true;
        self.changed = true;
    }

    /// 编辑窗口里的文字变了。
    pub fn reply_draft_changed(&mut self, text: &str) {
        if self.reply.draft != text {
            self.reply.draft = text.to_owned();
            // 输入条在编辑时由编辑窗口盖住，草稿只在收起后显示；仍标记变化，收起后输入条是新文字。
            self.changed = true;
        }
    }

    /// 语言菜单里选了一项（包括「自动」）：清掉「回复这一条…」记下的语言，这次回复按菜单的选择走。
    /// 配置由调用方用 [`set_reply_target`] 另行写入。
    pub fn clear_reply_to(&mut self) {
        if self.reply.reply_to.take().is_some() {
            self.changed = true;
        }
    }

    /// 提交草稿：去掉首尾空白后为空、或已有请求在途时什么也不做。
    pub fn submit_reply(&mut self, now: f64) {
        let text = self.reply.draft.trim().to_owned();
        self.submit_text(text, now);
    }

    /// Esc：在途时取消请求并回到编辑（状态 Idle，草稿保留）；否则收起编辑窗口并要求把焦点还给游戏。
    pub fn cancel_reply(&mut self) {
        if self.reply.state.is_translating() {
            self.drop_reply_request();
            self.reply.state = ReplyState::Idle;
        } else if self.reply.is_editing {
            self.reply.is_editing = false;
            self.reply.reply_to = None;
            self.reply.return_focus = true;
        }
        self.changed = true;
    }

    /// 编辑窗口失去焦点或浮窗被隐藏：收起编辑窗口，不动焦点；在途的请求继续。
    pub fn end_reply_editing(&mut self) {
        if self.reply.is_editing {
            self.reply.is_editing = false;
            self.reply.reply_to = None;
            self.changed = true;
        }
    }

    /// 卡片的「复制」：Done 时把译文放进剪贴板，成功后按钮变成「已复制 ✓」。
    pub fn copy_reply(&mut self) {
        let ReplyState::Done(result) = &self.reply.state else {
            return;
        };
        let copied = (self.clipboard)(&result.text);
        if let ReplyState::Done(result) = &mut self.reply.state {
            result.is_copied |= copied;
        }
        self.changed = true;
    }

    /// 点了卡片的文字：Done 或 Failed 时把原文放回草稿，重新打开编辑。
    pub fn edit_reply_result(&mut self) {
        let source = match &self.reply.state {
            ReplyState::Done(result) => result.source.clone(),
            ReplyState::Failed { source, .. } => source.clone(),
            _ => return,
        };
        self.reply.draft = source;
        self.reply.is_editing = true;
        self.changed = true;
    }

    /// 卡片的「重试」：Failed 时用同一句原文重新提交。
    pub fn retry_reply(&mut self, now: f64) {
        if let ReplyState::Failed { source, .. } = &self.reply.state {
            let source = source.clone();
            self.submit_text(source, now);
        }
    }

    /// 卡片的「×」：卡片消失；在途时一并取消请求。
    pub fn dismiss_reply(&mut self) {
        if self.reply.state.is_translating() {
            self.drop_reply_request();
        }
        self.reply.state = ReplyState::Idle;
        self.changed = true;
    }

    // MARK: 发送与答复

    /// 提交一句原文：解析接口与 Key，算回复语言与候选术语，发请求。解析失败时直接是 Failed。
    fn submit_text(&mut self, text: String, now: f64) {
        if text.is_empty() || self.reply.state.is_translating() || !self.is_enabled() {
            return;
        }
        // 先把状态设成 Translating：dispatch 建不了线程时会立即走 finish，结果覆盖这里的状态。
        self.reply.state = ReplyState::Translating { source: text.clone() };
        self.changed = true;
        let (endpoint, key) = match self.reply_endpoint(now) {
            Ok(ready) => ready,
            Err(failure) => {
                self.note(format!("回复翻译失败：{}", failure_log_name(&failure)));
                self.reply.state = ReplyState::Failed {
                    source: text,
                    failure,
                };
                return;
            }
        };
        let settings = self.settings();
        let source_language = self.reply_source_language();
        let target = self.reply_target();
        // 候选术语与提示词用同一句原文；没有星图数据时只有行话（5.4 节）。
        let data = self.context.as_ref().and_then(|c| c.static_data.clone());
        let candidates = terms::candidates(&text, data.as_deref(), GlossaryMatcher::shared(), &target);
        let content = prompt::content(
            &text,
            &candidates,
            source_language.raw(),
            &target,
            settings.reply.show_back_check,
        );
        let request = wire::request(&endpoint, key.as_deref(), &content);
        self.reply.generation += 1;
        self.note(format!("回复翻译：发送，候选术语 {} 个", candidates.len()));
        let purpose = Purpose::Reply(ReplyRequest {
            generation: self.reply.generation,
            source: text,
            target,
            source_language,
            terms: candidates,
        });
        // 建不了线程时 dispatch 已按网络失败走完 finish_reply，这时没有在途的请求。
        self.reply.serial = self.dispatch(request, purpose, &content, endpoint.kind, now);
    }

    /// 回复请求用的接口与 Key（规则同 pump 的 ready_endpoint，但不改队列）：
    /// 内存里没有这个预设的 Key 时读一次凭据管理器；读到了且队列正因缺 Key 暂停时顺带解除暂停。
    fn reply_endpoint(
        &mut self,
        now: f64,
    ) -> Result<(eveo_core::translation::Endpoint, Option<String>), Failure> {
        let settings = self
            .context
            .as_ref()
            .map(|c| c.general.translation_endpoint.clone())
            .unwrap_or_default();
        let endpoint = providers::resolve(&settings).map_err(Failure::NotConfigured)?;
        if uses_key(endpoint.provider)
            && (self.key_provider != Some(endpoint.provider) || !self.has_key_value())
        {
            self.load_key(endpoint.provider);
            let blocked_on_key = matches!(
                self.queue.status(),
                TranslationStatus::Blocked(Failure::MissingKey | Failure::KeychainUnavailable)
            );
            // 用户多半刚在凭据管理器里补了 Key：正向翻译也不必再等「立即重试」。
            if self.has_key_value() && blocked_on_key {
                self.restart(now);
            }
        }
        let key = self.key_for(&endpoint)?;
        Ok((endpoint, key))
    }

    /// 一个回复请求的答复（由 send.rs 的 finish 转来）：代次对得上才改状态。
    pub(super) fn finish_reply(
        &mut self,
        request: ReplyRequest,
        result: Result<HttpResponse, TransportError>,
        kind: ApiKind,
        milliseconds: u128,
    ) {
        // 取消、关掉功能或又提交了一次之后，旧答复不再显示，也不进剪贴板。
        if request.generation != self.reply.generation {
            return;
        }
        self.reply.serial = None;
        self.changed = true;
        match reply_outcome(result, kind) {
            Ok(answer) => {
                self.note(format!("回复翻译：收到，耗时 {milliseconds} 毫秒"));
                self.reply_succeeded(request, answer);
            }
            // 失败：原文保留在卡片上，编辑窗口与剪贴板都不动；队列的状态不变。
            Err(failure) => {
                self.note(format!(
                    "回复翻译失败：{}，耗时 {milliseconds} 毫秒",
                    failure_log_name(&failure)
                ));
                self.reply.state = ReplyState::Failed {
                    source: request.source,
                    failure,
                };
            }
        }
    }

    /// 成功：存缓存、自动复制、清草稿；autoCopy 与 returnToGame 都打开且已复制时收起编辑窗口并要求还焦点。
    fn reply_succeeded(&mut self, request: ReplyRequest, answer: ReplyAnswer) {
        let settings = self.settings().reply;
        // 核对行里的术语换回用户写的说法（5.7 节）：模型常把地名、舰船名留成译文里的写法。
        let back = answer
            .back
            .as_deref()
            .map(|back| terms::restore(back, &request.terms));
        // 「译文 → 核对」进缓存：用户在游戏里发出这句话后，聊天日志里的回显直接命中，不再请求（6.2 节）。
        // 没有核对（关了核对行，或模型没给）时存这次请求的原文：回显的本来就是用户自己写的这句话。
        let value = TranslatedText {
            text: back.clone().unwrap_or_else(|| request.source.clone()),
            source_language: Some(request.target.clone()),
        };
        self.cache.store(&value, &answer.text, request.source_language);
        let is_copied = settings.auto_copy && (self.clipboard)(&answer.text);
        // 草稿还是提交的那句话时清空；失败后改过草稿又点了「重试」时，改过的草稿保留。
        if self.reply.draft.trim() == request.source {
            self.reply.draft.clear();
        }
        self.reply.state = ReplyState::Done(ReplyResult {
            spans: terms::highlight(&answer.text, &request.terms),
            source: request.source,
            text: answer.text,
            back,
            target: request.target,
            is_copied,
        });
        self.reply.reply_to = None;
        // 没能放进剪贴板（被别的程序占着）时留在编辑里，用户可以点「复制」再试，不让他回到游戏后粘贴落空。
        if is_copied && settings.return_to_game && self.reply.is_editing {
            self.reply.is_editing = false;
            self.reply.return_focus = true;
        }
    }

    /// 丢掉在途的回复请求：代次加 1，记录删掉（线程的答复回来时找不到记录，直接忽略）。
    pub(super) fn drop_reply_request(&mut self) {
        self.reply.generation += 1;
        if let Some(serial) = self.reply.serial.take() {
            self.sent.remove(&serial);
        }
    }

    /// 关掉功能或停止（6.2 节）：取消在途的请求，卡片回到 Idle，编辑窗口收起。
    pub(super) fn reset_reply(&mut self) {
        self.drop_reply_request();
        self.reply.state = ReplyState::Idle;
        self.reply.is_editing = false;
        self.reply.reply_to = None;
        self.changed = true;
    }

    // MARK: 浮窗

    /// 翻译浮窗底部的输入条与卡片（7.1 节）：showBar 打开、正在编辑、或卡片不是 Idle 时有值。
    pub(super) fn reply_bar(&self) -> Option<OverlayReplyBar> {
        let settings = self.settings().reply;
        let reply = &self.reply;
        if !(settings.show_bar || reply.is_editing || !reply.state.is_idle()) {
            return None;
        }
        let language = self.language();
        let text = eveo_l10n::translation(language);
        // 按钮与占位文字写的是下一次提交会用的语言，与 submit_text 用同一条规则。
        let target = self.reply_target();
        let draft = match &reply.state {
            ReplyState::Translating { source } => source.clone(),
            _ => reply.draft.clone(),
        };
        let card = match &reply.state {
            ReplyState::Idle => None,
            ReplyState::Translating { .. } => {
                Some(OverlayReplyCard::Pending(text.reply_pending().to_owned()))
            }
            ReplyState::Done(result) => Some(OverlayReplyCard::Result {
                spans: result.spans.clone(),
                // 核对行：showBackCheck 关着或模型没给时不显示。
                back: result
                    .back
                    .as_deref()
                    .filter(|_| settings.show_back_check)
                    .map(|back| text.reply_back_check(back)),
                button: if result.is_copied {
                    text.reply_copied()
                } else {
                    text.reply_copy()
                }
                .to_owned(),
                is_copied: result.is_copied,
            }),
            ReplyState::Failed { failure, .. } => Some(OverlayReplyCard::Failure {
                text: text.reply_failed(&failure_text(language, failure)),
                button: text.reply_retry().to_owned(),
            }),
        };
        Some(OverlayReplyBar {
            placeholder: text.reply_placeholder(&display_name(&target)),
            language_label: chip_label(&target),
            draft,
            is_editing: reply.is_editing,
            card,
        })
    }

    // MARK: 辅助

    /// 源语言（用户写的语言）：翻译设置的目标语言，「跟随界面」时取界面语言。
    fn reply_source_language(&self) -> AppLanguage {
        self.settings().target_language.resolved(self.language())
    }

    /// 下一次提交会用的回复语言（3.2 节）：replyTo、当前频道手动选的语言、最近消息里最多的语言、英文。
    fn reply_target(&self) -> String {
        let settings = self.settings();
        let override_code = settings.reply.targets.get(&channel_key(&settings.channels));
        resolve(
            self.reply_source_language().raw(),
            self.reply.reply_to.as_deref(),
            override_code.map(String::as_str),
            &self.recent_languages(),
        )
    }

    /// 活动角色在缓冲里阶段是 Done 的消息的原文语言，旧的在前（3.2 节第 3 条的 recent）。
    fn recent_languages(&self) -> Vec<String> {
        let Some(active) = self.context.as_ref().and_then(|c| c.active_character.as_deref()) else {
            return Vec::new();
        };
        self.queue
            .items(active)
            .into_iter()
            .filter_map(|item| match item.phase {
                Phase::Done {
                    source_language: Some(code),
                    ..
                } => Some(code),
                _ => None,
            })
            .collect()
    }

    /// 活动角色缓冲里编号为 id 的消息的原文语言；不是 Done 或没有语言时为 None。
    fn line_language(&self, id: u64) -> Option<String> {
        let active = self.context.as_ref()?.active_character.as_deref()?;
        self.queue
            .items(active)
            .into_iter()
            .find(|item| item.id == id)
            .and_then(|item| match item.phase {
                Phase::Done { source_language, .. } => source_language,
                _ => None,
            })
    }
}

/// 答复换成译文与核对行：传输层的失败、HTTP 状态码与答复格式、答复里的 JSON 对象，任何一步失败都归成一种 Failure。
fn reply_outcome(
    result: Result<HttpResponse, TransportError>,
    kind: ApiKind,
) -> Result<ReplyAnswer, Failure> {
    let response = result.map_err(|error| wire::failure_for(&error))?;
    let answer = wire::answer(&response, kind)?;
    prompt::parse(&answer)
}
