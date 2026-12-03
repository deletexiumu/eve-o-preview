// SPDX-License-Identifier: GPL-3.0-or-later
//
// 预警与翻译浮窗的管理，对应 macOS 的 InfoOverlayManager 与 OverlayInteraction（docs/macos/design-intel-translate.md
// 8.3～8.7 节）。每个浮窗由三部分组成：
// - eveo-ui 的离屏宿主（OverlayHost）：Slint 组件与内容视图，画进内存；
// - 平台层的分层窗口（PanelWindow）：显示宿主画好的画面，收鼠标输入；
// - 手势状态机（与缩略图共用的 Gesture）：右键或 Alt+左键拖动移动、从边缘拖动缩放、右键单击弹菜单。
//
// 输入的分工：
// - 滚轮与悬停交给 Slint（列表滚动、记下光标下的行）。
// - 不带修饰键的左键：手势给出 Click 时交给 Slint（点新消息条）；按在边缘带上时由手势缩放。
// - 右键：手势判断拖动还是弹菜单；菜单在应用层弹（要用到配置与剪贴板），这里只报事件和光标下的行。
// 拖动中的 frame 直接设给窗口，不经过规划器；松开时报 DragEnded，由应用层写进配置。
//
// 画面的提交：16 毫秒一次的定时器检查各宿主是否要重画（内容、悬停、滚动、动画变了），要重画才提交；
// 处理完一条鼠标输入后也立即检查一次，悬停与滚动没有延迟。
//
// 回复翻译（docs/design-reply-translation.md 7.3 节、第 8 节）：输入条与卡片上的点击报成 OverlayEvent::Reply；
// 翻译浮窗还带一个原生的编辑窗口（ReplyEditor，属于浮窗窗口）。编辑窗口的显隐由应用层按控制器的 isEditing 决定，
// 位置由这里跟着输入条走：每次提交画面后核对文字区域，变了就挪（拖动、缩放、卡片出现都在这一步跟上）。
// 浮窗被隐藏时编辑窗口立即收起（不动焦点），应用层随后让控制器结束编辑。

//! 预警与翻译浮窗的管理。

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::time::Duration;

use eveo_app_core::event::DragContext;
use eveo_app_core::gesture::{Gesture, GestureOutput, Modifiers};
use eveo_core::geometry::{ScreenInfo, ScreenPoint, ScreenRect, size_scale_at};
use eveo_core::model::AppLanguage;
use eveo_core::overlay::planner::OverlayPresentation;
use eveo_core::overlay::{OverlayContent, OverlayKind, OverlayLine};
use eveo_platform_win::panel::{PanelInput, PanelWindow};
use eveo_platform_win::reply_editor::{EditorEvent, EditorFont, ReplyEditor};
use eveo_platform_win::thumbnail::{CursorShape, MouseButton};
use eveo_ui::overlay::ReplyClick;
use eveo_ui::overlay::host::OverlayHost;
use windows::Win32::Foundation::HWND;

use crate::app::{cursor_for, gesture_button};

/// 检查重画的间隔：约 60 帧每秒。没有变化时只是一次比较，开销可以忽略。
const FRAME_INTERVAL: Duration = Duration::from_millis(16);
/// 输入条文字的左内边距（逻辑像素，同 overlay_reply.slint 的 7）：编辑框里的文字与输入条的文字对齐。
const REPLY_TEXT_PADDING: f64 = 7.0;

/// 浮窗报给应用层的事件。
#[derive(Debug, Clone, PartialEq)]
pub enum OverlayEvent {
    /// 开始拖动（移动或缩放）。
    DragBegan(OverlayKind),
    /// 拖动结束，提交最终 frame（全局物理像素）。
    DragEnded(OverlayKind, ScreenRect),
    /// 拖动被取消（失去鼠标捕获），frame 回到拖动前。
    DragCancelled(OverlayKind),
    /// 右键单击：在 point 处弹菜单；row 是光标下那一行的下标。
    Menu {
        /// 哪个浮窗。
        kind: OverlayKind,
        /// 光标位置。
        point: ScreenPoint,
        /// 光标下的行；不在任何一行上时为 None。
        row: Option<usize>,
    },
    /// 点击了翻译浮窗标题栏右侧的频道切换按钮：在 point 处弹频道切换菜单。
    ChannelSwitcher {
        /// 哪个浮窗。
        kind: OverlayKind,
        /// 光标位置。
        point: ScreenPoint,
    },
    /// 点击了回复翻译的输入条或卡片（回复翻译设计 7.3 节）。
    Reply {
        /// 哪个浮窗（只有翻译浮窗有输入条）。
        kind: OverlayKind,
        /// 点了哪一处。
        click: ReplyClick,
        /// 光标位置（语言菜单弹在这里）。
        point: ScreenPoint,
    },
}

/// 按下时取拖动上下文的函数：参数是浮窗的种类与当前 frame。返回 None 表示不能拖动。
pub type DragContextProvider = Rc<dyn Fn(OverlayKind, ScreenRect) -> Option<DragContext>>;

/// 一个浮窗。
struct Panel {
    /// 种类。
    kind: OverlayKind,
    /// 离屏宿主。
    host: OverlayHost,
    /// 回复翻译的编辑窗口；第一次开始编辑时建。放在 window 之前：先销毁它，再销毁它所属的浮窗窗口。
    editor: Option<ReplyEditor>,
    /// 编辑窗口上一次摆放的屏幕矩形（物理像素），没变时不挪。
    editor_area: Option<(i32, i32, i32, i32)>,
    /// 分层窗口。
    window: PanelWindow,
    /// 手势状态机。
    gesture: Gesture,
    /// 当前 frame（全局物理像素）。
    frame: ScreenRect,
    /// 拖动开始前的 frame，取消时回到这里。
    frame_before_drag: ScreenRect,
    /// 所在屏幕的缩放比例。
    scale: f64,
    /// 左键按下已交给 Slint，松开也要交给它。
    left_in_slint: bool,
    /// 鼠标进入时取的拖动上下文，只用于悬停时判断边缘带（不必每次移动都重算吸附目标）。
    hover_context: Option<DragContext>,
}

impl Panel {
    /// 全局坐标换成相对窗口左上角的物理像素。
    /// 平台层给的是全局坐标（GetCursorPos），Slint 要的是窗口内的坐标；缩放比例由宿主再换成逻辑坐标。
    fn local(&self, point: ScreenPoint) -> (f64, f64) {
        (point.x - self.frame.x, point.y - self.frame.y)
    }

    /// 放到新的 frame：尺寸变了要按新尺寸重画（下一次提交时一起换位置）；只移动时直接挪窗口。
    /// 尺寸按四舍五入后的整数像素比较：拖动时的小数位移不会让宿主每次都整幅重画。
    fn set_frame(&mut self, frame: ScreenRect, scale: f64) {
        let size = |r: ScreenRect| (r.width.round() as u32, r.height.round() as u32);
        let resized = size(frame) != size(self.frame) || scale != self.scale;
        self.frame = frame;
        self.scale = scale;
        if resized {
            let (width, height) = size(frame);
            self.host.resize(width, height, scale as f32);
        } else {
            self.window
                .move_to(frame.x.round() as i32, frame.y.round() as i32);
        }
    }

    /// 要重画时画一帧并提交。
    /// 位置、尺寸与画面一起提交；画面没变时什么也不做（只移动的情形已在 set_frame 里挪过窗口）。
    /// 提交失败（窗口已销毁、GDI 资源耗尽）时丢掉这一帧，下一次变化时再试。
    fn flush(&mut self) {
        let frame = (
            self.frame.x.round() as i32,
            self.frame.y.round() as i32,
            self.frame.width.round() as i32,
            self.frame.height.round() as i32,
        );
        if let Some(bgra) = self.host.render() {
            let _ = self.window.present(frame, bgra);
        }
        self.follow_editor();
    }

    /// 输入条文字区域的屏幕矩形（物理像素）；没有输入条时为 None。
    fn reply_area(&self) -> Option<(i32, i32, i32, i32)> {
        let (x, y, width, height) = self.host.reply_text_area()?;
        Some((
            self.frame.x.round() as i32 + x,
            self.frame.y.round() as i32 + y,
            width,
            height,
        ))
    }

    /// 编辑框的左内边距（物理像素）。
    fn editor_padding(&self) -> i32 {
        (REPLY_TEXT_PADDING * self.scale).round() as i32
    }

    /// 编辑窗口开着时跟着输入条走：文字区域变了（浮窗移动、缩放、卡片出现后重新排版）就挪过去。
    /// 输入条不见了（关了输入条、内容换成预警）时收起，不动焦点。
    fn follow_editor(&mut self) {
        if !self.editor.as_ref().is_some_and(ReplyEditor::is_shown) {
            return;
        }
        let area = self.reply_area();
        if area == self.editor_area {
            return;
        }
        self.editor_area = area;
        let padding = self.editor_padding();
        if let Some(editor) = self.editor.as_mut() {
            match area {
                Some(area) => editor.place(area, padding),
                None => editor.hide(false),
            }
        }
    }

    /// 编辑框的字体：与浮窗相同的字体与字号，按浮窗所在屏幕的缩放比例。
    fn editor_font(&self) -> EditorFont {
        let view = self.host.view().borrow();
        EditorFont {
            family: view.window().get_ui_font().to_string(),
            size: f64::from(view.window().get_font_size()),
            scale: self.scale,
        }
    }

    /// 处理一条鼠标输入，返回要报给应用层的事件。
    ///
    /// 事件先收在返回值里，由调用方在放开浮窗的借用之后再放进共用的队列，应用层处理事件时可以再借用浮窗。
    fn handle(&mut self, input: PanelInput, provider: &DragContextProvider) -> Vec<OverlayEvent> {
        let mut events = Vec::new();
        match input {
            PanelInput::Enter => {
                self.hover_context = provider(self.kind, self.frame);
            }
            PanelInput::Move { point, modifiers } => {
                if self.gesture_active() {
                    let outputs = self.gesture.moved(point, modifiers.shift);
                    self.apply_outputs(outputs, point, &mut events);
                } else {
                    let edges = self.gesture.hover_edges(point, self.hover_context.as_ref());
                    self.window.set_cursor(cursor_for(edges));
                }
                // 悬停与按住左键的移动都交给 Slint（悬停色、光标下的行）。
                let (x, y) = self.local(point);
                self.host.pointer_moved(x, y);
            }
            PanelInput::Press {
                button,
                modifiers,
                point,
            } => {
                let context = provider(self.kind, self.frame);
                let modifiers = Modifiers {
                    ctrl: modifiers.ctrl,
                    alt: modifiers.alt,
                    shift: modifiers.shift,
                };
                let outputs = self
                    .gesture
                    .press(gesture_button(button), modifiers, point, context);
                self.apply_outputs(outputs, point, &mut events);
            }
            PanelInput::Release { button, point } => {
                let outputs = self.gesture.release(gesture_button(button));
                self.apply_outputs(outputs, point, &mut events);
                if button == MouseButton::Left && self.left_in_slint {
                    self.left_in_slint = false;
                    let (x, y) = self.local(point);
                    self.host.left_button(x, y, false);
                    if self.host.take_channel_switcher_clicked() {
                        events.push(OverlayEvent::ChannelSwitcher {
                            kind: self.kind,
                            point,
                        });
                    }
                    // 回复翻译的点击按发生顺序报（一次松开通常只有一个）。
                    for click in self.host.take_reply_clicks() {
                        events.push(OverlayEvent::Reply {
                            kind: self.kind,
                            click,
                            point,
                        });
                    }
                }
            }
            // 滚轮不经过手势：拖动中滚动也照常翻列表，与 macOS 一致。
            PanelInput::Wheel { delta, point } => {
                let (x, y) = self.local(point);
                self.host.wheel(x, y, delta);
            }
            PanelInput::Leave => {
                self.host.pointer_exited();
                self.window.set_cursor(CursorShape::Arrow);
            }
            // 失去捕获（弹出了菜单、Alt+Tab）：拖动作废，回到拖动前的位置；交给 Slint 的左键按下也作废。
            PanelInput::CaptureLost => {
                if self.gesture.cancel() {
                    let (before, scale) = (self.frame_before_drag, self.scale);
                    self.set_frame(before, scale);
                    events.push(OverlayEvent::DragCancelled(self.kind));
                }
                self.left_in_slint = false;
            }
        }
        events
    }

    /// 手势是否在进行中（按下之后、松开之前）。按下后即使还没开始拖动，移动也要交给手势判断阈值。
    fn gesture_active(&self) -> bool {
        self.gesture != Gesture::new()
    }

    /// 执行手势的输出。
    fn apply_outputs(
        &mut self,
        outputs: Vec<GestureOutput>,
        point: ScreenPoint,
        events: &mut Vec<OverlayEvent>,
    ) {
        for output in outputs {
            match output {
                // 不带修饰键的左键：交给 Slint 当作按下（松开时再交一次，Slint 才算一次点击）。
                GestureOutput::Click => {
                    let (x, y) = self.local(point);
                    self.host.left_button(x, y, true);
                    self.left_in_slint = true;
                }
                // Ctrl+左键在缩略图上是最小化客户端，浮窗没有对应的动作。
                GestureOutput::Minimize => {}
                GestureOutput::Menu => events.push(OverlayEvent::Menu {
                    kind: self.kind,
                    point,
                    row: self.host.hovered_row(),
                }),
                GestureOutput::DragBegan(base) => {
                    self.frame_before_drag = self.frame;
                    let scale = self.scale;
                    self.set_frame(base, scale);
                    events.push(OverlayEvent::DragBegan(self.kind));
                }
                GestureOutput::LiveFrame(frame) => {
                    let scale = self.scale;
                    self.set_frame(frame, scale);
                }
                GestureOutput::DragEnded(frame) => {
                    let scale = self.scale;
                    self.set_frame(frame, scale);
                    events.push(OverlayEvent::DragEnded(self.kind, frame));
                }
            }
        }
    }
}

/// 两个浮窗与它们共用的事件队列、拖动上下文与定时器。
pub struct InfoOverlays {
    /// 已建的浮窗。
    panels: Rc<RefCell<Vec<Rc<RefCell<Panel>>>>>,
    /// 待应用层处理的事件。
    events: Rc<RefCell<VecDeque<OverlayEvent>>>,
    /// 取拖动上下文的函数。
    provider: DragContextProvider,
    /// 界面语言。
    language: AppLanguage,
    /// 检查重画的定时器；有浮窗时运行。
    timer: slint::Timer,
}

impl InfoOverlays {
    /// 建管理器；provider 在按下鼠标时给出拖动上下文（吸附目标、尺寸上下限、是否锁定）。
    pub fn new(language: AppLanguage, provider: DragContextProvider) -> Self {
        Self {
            panels: Rc::default(),
            events: Rc::default(),
            provider,
            language,
            timer: slint::Timer::default(),
        }
    }

    /// 按规划结果建、改、关浮窗。正在拖动的浮窗不改 frame，免得和鼠标抢位置。
    ///
    /// 缩放比例按 frame 中心所在的屏幕取：浮窗跨在两块屏幕之间时按大部分所在的那块画，字不会忽大忽小。
    pub fn apply(&mut self, presentations: &[OverlayPresentation], screens: &[ScreenInfo]) {
        // 不在结果里的浮窗（功能关了）关掉。
        self.panels
            .borrow_mut()
            .retain(|p| presentations.iter().any(|x| x.kind == p.borrow().kind));
        for presentation in presentations {
            let Some(panel) = self
                .panel(presentation.kind)
                .or_else(|| self.create(presentation.kind))
            else {
                continue;
            };
            let mut panel = panel.borrow_mut();
            if !panel.gesture.is_dragging() {
                let scale = size_scale_at(screens, presentation.frame.center());
                panel.set_frame(presentation.frame, scale);
            }
            let view = panel.host.view().borrow();
            view.set_appearance(presentation.opacity, presentation.font_size);
            view.set_locked(presentation.is_locked);
            drop(view);
            // 盖在全屏客户端上也是置顶；每次都设，后显示的置顶窗口在前，浮窗不会被缩略图盖住以外的置顶窗口挡住。
            panel
                .window
                .set_topmost(presentation.is_always_on_top || presentation.is_over_full_screen);
            panel.window.set_shown(presentation.is_visible);
            // 浮窗被隐藏：编辑窗口立即收起，不动焦点（回复翻译设计第 8 节，控制器由应用层随后结束编辑）。
            if !presentation.is_visible
                && let Some(editor) = panel.editor.as_mut()
            {
                editor.hide(false);
            }
            panel.flush();
        }
        self.update_timer();
    }

    /// 显示新内容。
    pub fn set_content(&self, kind: OverlayKind, content: &OverlayContent) {
        if let Some(panel) = self.panel(kind) {
            let mut panel = panel.borrow_mut();
            panel.host.view().borrow_mut().set_content(content);
            panel.flush();
        }
    }

    /// 换界面语言。
    pub fn set_language(&mut self, language: AppLanguage) {
        self.language = language;
        for panel in self.panels.borrow().iter() {
            panel.borrow().host.view().borrow_mut().set_language(language);
        }
    }

    /// 取走待处理的事件。
    pub fn drain_events(&self) -> Vec<OverlayEvent> {
        self.events.borrow_mut().drain(..).collect()
    }

    /// 浮窗列表第 row 行的消息（菜单的「复制」「在浏览器中打开」用）。
    pub fn line(&self, kind: OverlayKind, row: usize) -> Option<OverlayLine> {
        let panel = self.panel(kind)?;
        let panel = panel.borrow();
        let view = panel.host.view().borrow();
        view.line(row).cloned()
    }

    /// 菜单的「滚动到最新」。
    pub fn scroll_to_latest(&self, kind: OverlayKind) {
        if let Some(panel) = self.panel(kind) {
            panel.borrow().host.view().borrow_mut().scroll_to_latest();
        }
    }

    /// 清除浮窗的悬停状态并重画：弹出模态菜单关闭后，窗口可能收不到 WM_MOUSELEAVE，这里主动复位。
    pub fn clear_hover(&self, kind: OverlayKind) {
        if let Some(panel) = self.panel(kind) {
            let mut panel = panel.borrow_mut();
            panel.host.pointer_exited();
            panel.flush();
        }
    }

    /// 显示回复翻译的编辑窗口（回复翻译设计第 8 节）：浮窗可见且有输入条时盖在文字区域上。
    ///
    /// - 还没显示：建窗口（第一次时，handler 给出事件处理函数）、设文字、拿到键盘焦点。
    /// - 已在显示：只在文字与 text 不同时改文字（控制器改了草稿，例如点了卡片的文字），并更新只读状态。
    ///
    /// 返回编辑窗口是否在显示。浮窗不可见、没有输入条或建不了窗口时返回 false。
    pub fn show_reply_editor(
        &self,
        kind: OverlayKind,
        text: &str,
        read_only: bool,
        handler: impl FnOnce() -> Box<dyn FnMut(EditorEvent)>,
    ) -> bool {
        let Some(panel) = self.panel(kind) else {
            return false;
        };
        let mut panel = panel.borrow_mut();
        // 先把最新内容画出来：输入条可能刚出现（关着输入条时按热键），文字区域要按新排版取。
        panel.flush();
        let Some(area) = panel.reply_area().filter(|_| panel.window.is_shown()) else {
            return false;
        };
        if panel.editor.is_none() {
            let Ok(editor) = ReplyEditor::create(panel.window.hwnd()) else {
                return false;
            };
            editor.set_event_handler(handler());
            panel.editor = Some(editor);
        }
        let padding = panel.editor_padding();
        let font = panel.editor_font();
        let panel = &mut *panel;
        let Some(editor) = panel.editor.as_mut() else {
            return false;
        };
        if editor.is_shown() {
            if editor.text() != text {
                editor.set_text(text);
            }
        } else {
            editor.show(area, padding, &font, text);
        }
        editor.set_read_only(read_only);
        panel.editor_area = Some(area);
        true
    }

    /// 收起回复翻译的编辑窗口；return_focus 为真时把开始编辑前的前台窗口设回前台。
    pub fn hide_reply_editor(&self, kind: OverlayKind, return_focus: bool) {
        if let Some(panel) = self.panel(kind)
            && let Some(editor) = panel.borrow_mut().editor.as_mut()
        {
            editor.hide(return_focus);
        }
    }

    /// 编辑窗口在显示时的句柄：弹菜单时用它当菜单的主人，菜单不会让编辑窗口失去焦点。
    pub fn reply_editor_window(&self, kind: OverlayKind) -> Option<HWND> {
        let panel = self.panel(kind)?;
        let panel = panel.borrow();
        panel
            .editor
            .as_ref()
            .filter(|editor| editor.is_shown())
            .map(ReplyEditor::hwnd)
    }

    /// 找浮窗。
    fn panel(&self, kind: OverlayKind) -> Option<Rc<RefCell<Panel>>> {
        self.panels
            .borrow()
            .iter()
            .find(|p| p.borrow().kind == kind)
            .cloned()
    }

    /// 建一个浮窗并接上输入处理。建不了（系统资源耗尽、Slint 出错）时返回 None，功能照常运行，只是看不到浮窗。
    ///
    /// 输入处理函数只持有浮窗的弱引用：浮窗被关掉（功能关闭）后，窗口过程里迟到的消息直接忽略。
    fn create(&self, kind: OverlayKind) -> Option<Rc<RefCell<Panel>>> {
        let host = OverlayHost::new(self.language).ok()?;
        let window = PanelWindow::create().ok()?;
        let panel = Rc::new(RefCell::new(Panel {
            kind,
            host,
            editor: None,
            editor_area: None,
            window,
            gesture: Gesture::new(),
            frame: ScreenRect::new(0.0, 0.0, 0.0, 0.0),
            frame_before_drag: ScreenRect::new(0.0, 0.0, 0.0, 0.0),
            scale: 1.0,
            left_in_slint: false,
            hover_context: None,
        }));
        let weak: Weak<RefCell<Panel>> = Rc::downgrade(&panel);
        let events = self.events.clone();
        let provider = self.provider.clone();
        panel.borrow().window.set_input_handler(move |input| {
            let Some(panel) = weak.upgrade() else {
                return;
            };
            // 浮窗正被别处借用（不应发生：输入只在消息循环里派发）时丢掉这条输入，不让程序崩溃。
            let Ok(mut panel) = panel.try_borrow_mut() else {
                return;
            };
            let produced = panel.handle(input, &provider);
            panel.flush();
            events.borrow_mut().extend(produced);
        });
        self.panels.borrow_mut().push(panel.clone());
        Some(panel)
    }

    /// 有浮窗时运行检查重画的定时器，没有时停掉。
    /// 定时器在 Slint 的事件循环里运行，和窗口过程在同一个线程上，不会与输入处理同时借用浮窗。
    fn update_timer(&self) {
        if self.panels.borrow().is_empty() {
            self.timer.stop();
            return;
        }
        if self.timer.running() {
            return;
        }
        let panels = Rc::downgrade(&self.panels);
        self.timer
            .start(slint::TimerMode::Repeated, FRAME_INTERVAL, move || {
                let Some(panels) = panels.upgrade() else {
                    return;
                };
                for panel in panels.borrow().iter() {
                    if let Ok(mut panel) = panel.try_borrow_mut() {
                        panel.flush();
                    }
                }
            });
    }
}
