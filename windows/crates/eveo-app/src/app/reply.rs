// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的接线（docs/design-reply-translation.md 7.3～7.5 节、第 8 节）。规则都在翻译控制器里
// （eveo-app-core 的 translation::reply），这里只把界面的动作交给它，再按它的状态摆放编辑窗口：
// - 浮窗输入条与卡片的点击（OverlayEvent::Reply）、右键菜单的两项、语言菜单、热键 ReplyInput；
// - 编辑窗口的事件（文字变化、Enter、Esc、失去焦点）经 Input::Reply 排队进来；
// - 每次动作之后 sync_reply_editor：控制器的 isEditing 为真且翻译浮窗可见时显示编辑窗口，否则收起；
//   收起时按 take_reply_return_focus 决定是否把焦点还给开始编辑前的窗口（取消、成功后的 returnToGame）；
//   编辑窗口显示与否报给协调器（Event::ReplyComposing），规划器据此把这段时间当作仍在游戏里。
// 隐私：原文、译文都不写日志（控制器只记条数与耗时）。

//! 回复翻译的接线。

use std::rc::Rc;

use eveo_app_core::Event;
use eveo_app_core::translation::TranslationController;
use eveo_app_core::translation::reply::set_reply_target;
use eveo_core::geometry::ScreenPoint;
use eveo_core::overlay::OverlayKind;
use eveo_core::translation::reply::ReplyState;
use eveo_platform_win::menu;
use eveo_platform_win::reply_editor::EditorEvent;
use eveo_ui::overlay::ReplyClick;

use super::intel::wall_clock;
use super::{App, Input, Runtime, post};
use crate::menus::{self, ReplyLanguageChoice};

/// 编辑窗口报来的事件，排队后交给控制器。
#[derive(Debug, Clone)]
pub(super) enum ReplyInput {
    /// 编辑窗口的一个事件。
    Editor(EditorEvent),
}

impl App {
    /// 翻译控制器；翻译功能没有接上时为 None。
    fn reply_controller(&mut self) -> Option<&mut TranslationController> {
        self.chat.features.translation_mut()
    }

    /// 翻译浮窗是否可见。
    fn translation_overlay_visible(&self) -> bool {
        self.chat.features.visible().contains(&OverlayKind::Translation)
    }

    /// 编辑窗口的事件（第 8 节的表）。
    pub(super) fn reply_input(&mut self, input: ReplyInput, runtime: &Rc<Runtime>) {
        let ReplyInput::Editor(event) = input;
        let now = wall_clock();
        let Some(controller) = self.reply_controller() else {
            return;
        };
        match event {
            // 打字只改草稿：输入条在编辑时被编辑窗口盖住，不必立即重画浮窗。
            EditorEvent::Changed(text) => {
                controller.reply_draft_changed(&text);
                return;
            }
            EditorEvent::Submit => controller.submit_reply(now),
            EditorEvent::Cancel => controller.cancel_reply(),
            EditorEvent::FocusLost => controller.end_reply_editing(),
        }
        self.reply_changed(runtime);
    }

    /// 浮窗输入条与卡片的点击（7.3 节）。
    pub(super) fn reply_click(&mut self, click: ReplyClick, point: ScreenPoint, runtime: &Rc<Runtime>) {
        if click == ReplyClick::Language {
            self.reply_language_menu(point, runtime);
            return;
        }
        let now = wall_clock();
        let Some(controller) = self.reply_controller() else {
            return;
        };
        match click {
            ReplyClick::TextArea => controller.begin_reply(None),
            // 主按钮：结果卡片是「复制」，失败卡片是「重试」；翻译中的卡片没有主按钮。
            ReplyClick::Primary => match controller.reply_state() {
                ReplyState::Done(_) => controller.copy_reply(),
                ReplyState::Failed { .. } => controller.retry_reply(now),
                _ => {}
            },
            ReplyClick::Dismiss => controller.dismiss_reply(),
            ReplyClick::CardText => controller.edit_reply_result(),
            ReplyClick::Language => {}
        }
        self.reply_changed(runtime);
    }

    /// 热键 ReplyInput（7.5 节）：翻译浮窗可见时，没在编辑就开始编辑，正在编辑就取消；不可见时什么也不做。
    pub(super) fn reply_hotkey(&mut self, runtime: &Rc<Runtime>) {
        if !self.translation_overlay_visible() {
            return;
        }
        let Some(controller) = self.reply_controller() else {
            return;
        };
        if controller.reply_is_editing() {
            controller.cancel_reply();
        } else {
            controller.begin_reply(None);
        }
        self.reply_changed(runtime);
    }

    /// 右键菜单的「回复这一条…」：记下那一行的原文语言并开始编辑。
    pub(super) fn reply_to_line(&mut self, line_id: u64, runtime: &Rc<Runtime>) {
        if let Some(controller) = self.reply_controller() {
            controller.begin_reply(Some(line_id));
            self.reply_changed(runtime);
        }
    }

    /// 右键菜单的「显示输入条」：切换当前方案的 reply.showBar，交给协调器保存。
    pub(super) fn toggle_reply_bar(&mut self, runtime: &Rc<Runtime>) {
        let mut config = self.coordinator.config().clone();
        let Some(profile) = config.active_profile_mut() else {
            return;
        };
        profile.translation.reply.show_bar = !profile.translation.reply.show_bar;
        self.send(Event::ConfigEdited(config), runtime);
    }

    /// 弹菜单时的主人窗口：编辑窗口开着时用它，菜单不会让编辑窗口失去焦点而收起；否则用托盘的主消息窗口。
    pub(super) fn reply_menu_owner(&self, kind: OverlayKind) -> windows::Win32::Foundation::HWND {
        self.chat
            .overlays
            .reply_editor_window(kind)
            .unwrap_or_else(|| self.tray.hwnd())
    }

    /// 语言菜单（7.4 节）：选中后写当前频道的回复语言（setReplyTarget），交给协调器校验与保存。
    fn reply_language_menu(&mut self, point: ScreenPoint, runtime: &Rc<Runtime>) {
        let Some(controller) = self.chat.features.translation() else {
            return;
        };
        let model = controller.reply_language_menu();
        let entries = menus::reply_language_menu(&model, self.language);
        let owner = self.reply_menu_owner(OverlayKind::Translation);
        let chosen = menu::popup(owner, point, &entries);
        // 模态菜单关闭后光标可能已不在浮窗上，清掉按钮的悬停色。
        self.chat.overlays.clear_hover(OverlayKind::Translation);
        let Some(choice) = chosen
            .ok()
            .flatten()
            .and_then(|id| menus::reply_language_choice(id, &model))
        else {
            return;
        };
        let code = match &choice {
            ReplyLanguageChoice::Automatic => None,
            ReplyLanguageChoice::Language(code) => Some(code.as_str()),
        };
        // 选了语言（包括「自动」）就不再按「回复这一条…」记下的语言走，语言按钮立即换成菜单选的结果。
        if let Some(controller) = self.reply_controller() {
            controller.clear_reply_to();
        }
        self.refresh_overlay(OverlayKind::Translation);
        let mut config = self.coordinator.config().clone();
        let Some(profile) = config.active_profile_mut() else {
            return;
        };
        set_reply_target(&mut profile.translation, code);
        // 选的就是当前生效的一项时配置不变，不打扰协调器。
        if &config != self.coordinator.config() {
            self.send(Event::ConfigEdited(config), runtime);
        }
    }

    /// 控制器的回复状态变了：立即重画翻译浮窗（不等定时器），再按 isEditing 摆放编辑窗口。
    fn reply_changed(&mut self, runtime: &Rc<Runtime>) {
        self.refresh_overlay(OverlayKind::Translation);
        self.sync_reply_editor(runtime);
    }

    /// 按控制器的状态显示或收起编辑窗口（第 8 节），并把「正在输入」报给协调器。
    ///
    /// 在每次回复动作之后、浮窗规划之后与定时器里（请求的结果到达后）调用；状态没变时只是几次比较。
    pub(super) fn sync_reply_editor(&mut self, runtime: &Rc<Runtime>) {
        let visible = self.translation_overlay_visible();
        let Some(controller) = self.chat.features.translation_mut() else {
            return;
        };
        // 浮窗被隐藏（离开游戏、菜单隐藏、功能关掉）时结束编辑，草稿保留。
        if controller.reply_is_editing() && !visible {
            controller.end_reply_editing();
        }
        let editing = controller.reply_is_editing();
        let return_focus = controller.take_reply_return_focus();
        let draft = controller.reply_draft().to_owned();
        let read_only = controller.reply_state().is_translating();
        let mut shown = false;
        if editing {
            // 事件处理函数只排队：它在编辑窗口的窗口过程里被调用，那时应用可能正被借用。
            let weak = Rc::downgrade(runtime);
            shown = self
                .chat
                .overlays
                .show_reply_editor(OverlayKind::Translation, &draft, read_only, || {
                    Box::new(move |event| post(&weak, Input::Reply(ReplyInput::Editor(event))))
                });
            // 放不下编辑窗口（浮窗还没画出来、没有输入条）：结束编辑，输入条照常显示草稿。
            if !shown && let Some(controller) = self.chat.features.translation_mut() {
                controller.end_reply_editing();
                self.refresh_overlay(OverlayKind::Translation);
            }
        } else {
            self.chat
                .overlays
                .hide_reply_editor(OverlayKind::Translation, return_focus);
        }
        // 「正在输入」变了才报：协调器据此重算缩略图与浮窗的可见性（规划器把这段时间当作仍在游戏里）。
        if shown != self.chat.reply_composing {
            self.chat.reply_composing = shown;
            // 排进队列，本轮处理完后再交给协调器：这里可能在执行协调器的效果中途。
            runtime
                .queue
                .borrow_mut()
                .push_back(Input::Event(Event::ReplyComposing(shown)));
        }
    }
}
