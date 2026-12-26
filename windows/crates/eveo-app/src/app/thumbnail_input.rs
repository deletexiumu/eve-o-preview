// SPDX-License-Identifier: GPL-3.0-or-later
//
// 缩略图窗口的鼠标输入（架构文档 4.4 节）：交给每个缩略图的手势状态机，再把输出换成协调器事件或窗口移动。
// 从 app.rs 拆出（文件行数上限），逻辑未变；浮窗的手势在 overlays 模块，复用这里的按键与光标换算。

//! 缩略图的手势。

use std::rc::Rc;

use eveo_app_core::Event;
use eveo_app_core::gesture::{Button, GestureOutput, Modifiers};
use eveo_core::layout::ResizeEdges;
use eveo_core::model::WindowId;
use eveo_platform_win::thumbnail::{CursorShape, MouseButton, ThumbnailInput};

use super::{App, Runtime};

impl App {
    /// 缩略图窗口的鼠标输入交给它的手势状态机，再把输出换成协调器事件或窗口移动。
    pub(super) fn thumbnail_input(&mut self, id: WindowId, input: ThumbnailInput, runtime: &Rc<Runtime>) {
        let outputs = match input {
            ThumbnailInput::Enter => {
                self.send(Event::HoverChanged { id, hovering: true }, runtime);
                Vec::new()
            }
            ThumbnailInput::Leave => {
                // 拖动中鼠标被捕获，离开不算结束悬停；松开后再离开时才算。
                if !self.thumbnails.gesture(id).is_some_and(|g| g.is_dragging()) {
                    self.send(Event::HoverChanged { id, hovering: false }, runtime);
                }
                Vec::new()
            }
            ThumbnailInput::Press {
                button,
                modifiers,
                point,
            } => {
                let context = self.coordinator.drag_context(id);
                let modifiers = Modifiers {
                    ctrl: modifiers.ctrl,
                    alt: modifiers.alt,
                    shift: modifiers.shift,
                };
                // 上下文在按下时取一次：拖动开始前客户端可能消失，手势按「不能拖动」处理。
                self.thumbnails
                    .gesture(id)
                    .map(|g| g.press(gesture_button(button), modifiers, point, context))
                    .unwrap_or_default()
            }
            ThumbnailInput::Move { point, modifiers } => {
                let context = self.coordinator.drag_context(id);
                let Some(gesture) = self.thumbnails.gesture(id) else {
                    return;
                };
                let outputs = gesture.moved(point, modifiers.shift);
                let edges = gesture.hover_edges(point, context.as_ref());
                self.thumbnails.set_cursor(id, cursor_for(edges));
                outputs
            }
            ThumbnailInput::Release(button) => self
                .thumbnails
                .gesture(id)
                .map(|g| g.release(gesture_button(button)))
                .unwrap_or_default(),
            ThumbnailInput::CaptureLost => {
                if self.thumbnails.gesture(id).is_some_and(|g| g.cancel()) {
                    self.send(Event::DragCancelled(id), runtime);
                }
                Vec::new()
            }
        };
        for output in outputs {
            self.gesture_output(id, output, runtime);
        }
    }

    /// 执行手势的一个输出。
    fn gesture_output(&mut self, id: WindowId, output: GestureOutput, runtime: &Rc<Runtime>) {
        let topmost = self.coordinator.profile().behavior.always_on_top;
        match output {
            GestureOutput::Click => self.send(Event::ThumbnailClicked(id), runtime),
            GestureOutput::Minimize => self.send(Event::ThumbnailMinimizeRequested(id), runtime),
            GestureOutput::Menu => self.context_menu(id, runtime),
            GestureOutput::DragBegan(frame) => {
                self.thumbnails.set_live_frame(id, frame, topmost);
                self.send(Event::DragBegan(id), runtime);
            }
            GestureOutput::LiveFrame(frame) => {
                self.thumbnails.set_live_frame(id, frame, topmost);
                // 打开了同步缩放时，协调器据此让其他缩略图跟上。没打开时不送：
                // 每个事件之后都会刷新设置窗口的状态，鼠标每动一下都做一遍没有必要。
                if self.coordinator.profile().thumbnail.sync_resize {
                    self.send(Event::DragMoved { id, frame }, runtime);
                }
            }
            GestureOutput::DragEnded(frame) => self.send(Event::DragEnded { id, frame }, runtime),
        }
    }
}

/// 平台层的鼠标按键换成手势状态机的按键。两边各自定义，是因为 app-core 不依赖平台层。
pub(crate) fn gesture_button(button: MouseButton) -> Button {
    match button {
        MouseButton::Left => Button::Left,
        MouseButton::Right => Button::Right,
    }
}

/// 缩放边对应的光标形状。
pub(crate) fn cursor_for(edges: ResizeEdges) -> CursorShape {
    let horizontal = edges.contains(ResizeEdges::LEFT) || edges.contains(ResizeEdges::RIGHT);
    let vertical = edges.contains(ResizeEdges::TOP) || edges.contains(ResizeEdges::BOTTOM);
    let main_diagonal = (edges.contains(ResizeEdges::LEFT) && edges.contains(ResizeEdges::TOP))
        || (edges.contains(ResizeEdges::RIGHT) && edges.contains(ResizeEdges::BOTTOM));
    match (horizontal, vertical) {
        (true, true) if main_diagonal => CursorShape::SizeNorthwestSoutheast,
        (true, true) => CursorShape::SizeNortheastSouthwest,
        (true, false) => CursorShape::SizeWestEast,
        (false, true) => CursorShape::SizeNorthSouth,
        (false, false) => CursorShape::Arrow,
    }
}
