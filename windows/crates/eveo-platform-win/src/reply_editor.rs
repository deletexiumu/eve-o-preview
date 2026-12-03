// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的编辑窗口（docs/design-reply-translation.md 第 8 节「Windows」）。浮窗面板永不成为焦点窗口，
// 输入要用一个能拿到键盘的窗口：这里是属于浮窗窗口的 WS_POPUP 窗口，里面一个单行的系统 EDIT 控件。
//
// - 外观：EDIT 带 ES_AUTOHSCROLL，字体与浮窗相同并按浮窗的缩放比例换成像素，白字，底色 #1F1F1F（与输入条
//   编辑中的底色相近）。弹出窗口盖住输入条的文字区域，EDIT 在里面左对齐（左内边距同 Slint 的文字）、垂直居中。
// - 输入法、光标、选择与剪贴板都用系统控件自带的；至多 500 个字符（EM_SETLIMITTEXT，按 UTF-16 单元计）。
// - Enter 与 Esc：子类化 EDIT 的窗口过程截取。输入法组字时 Enter、Esc 归输入法：组字中按键的虚拟键码是
//   VK_PROCESSKEY，另外再查一次组字串，有内容时原样交给 EDIT。对应的 WM_CHAR（回车、Esc）也吞掉，免得系统响一声。
// - Ctrl+A 全选：应用没有带 Common Controls 6 的清单，系统 EDIT 是旧版，不认 Ctrl+A（真机 2026-12-04 实测）。
//   子类过程在 Ctrl 按着、Alt 没按（排除 AltGr）、且输入法不在组字时自己发 EM_SETSEL(0, -1)，并吞掉对应的
//   WM_CHAR 0x01。组字中不全选：微信输入法组字时把 Ctrl+A 原样交出来（真机实测），全选后上屏会替换掉已有的文字。
// - 文字变化（EN_CHANGE）与失去焦点（弹出窗口变为非活动）报给应用层设的处理函数；程序自己设文字、
//   自己收起窗口时不报（quiet 标志）。
// - 显示前记下 GetForegroundWindow()，再用 activation 模块把弹出窗口设为前台、焦点给 EDIT。收起时按调用方的
//   要求把记下的窗口设回前台（取消、成功后的 returnToGame）；因为失去焦点而收起时不动焦点。
//
// 处理函数与窗口状态放在线程局部的表里，以弹出窗口的句柄为键；窗口、子类过程与处理函数都在主线程上。

//! 回复翻译的编辑窗口。

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET, DeleteObject,
    FW_NORMAL, FillRect, GetDC, GetTextMetricsW, HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS, ReleaseDC,
    SelectObject, SetBkColor, SetTextColor, TEXTMETRICW,
};
use windows::Win32::UI::Input::Ime::{
    GCS_COMPSTR, ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_RETURN,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetForegroundWindow, GetWindowTextLengthW,
    GetWindowTextW, HMENU, HWND_TOPMOST, IsWindow, SW_HIDE, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SendMessageW, SetWindowPos, SetWindowTextW, ShowWindow, WA_INACTIVE, WM_ACTIVATE, WM_CHAR, WM_CLOSE,
    WM_COMMAND, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_ERASEBKGND, WM_KEYDOWN, WM_NCDESTROY, WM_SETFONT,
    WS_CHILD, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, Result, w};

use crate::text::{from_wide, wide};
use crate::{activation, window_class, window_id};

/// 编辑框至多的字符数（设计第 8 节）。
pub const MAX_CHARACTERS: usize = 500;

// EDIT 控件的消息与通知。写成数字是为了不为几个常量引入整个 Win32_UI_Controls 模块（同 shell 模块的做法）。
/// 设文字上限。
const EM_SETLIMITTEXT: u32 = 0x00C5;
/// 设只读。
const EM_SETREADONLY: u32 = 0x00CF;
/// 设选择范围（起点与终点相同时就是光标位置）。
const EM_SETSEL: u32 = 0x00B1;
/// 文字变了（WM_COMMAND 的高 16 位）。
const EN_CHANGE: u32 = 0x0300;
/// EDIT 的单行自动横向滚动样式。
const ES_AUTOHSCROLL: u32 = 0x0080;

/// EDIT 在弹出窗口里的控件编号。
const EDIT_ID: usize = 1;
/// 子类过程的编号；同一个 EDIT 上只装这一个。
const SUBCLASS_ID: usize = 0x4556_5245; // "EVRE"
/// 底色 #1F1F1F（COLORREF 是 0x00BBGGRR，灰色三个分量相同）。
const BACKGROUND: COLORREF = COLORREF(0x001F_1F1F);
/// 白色文字。
const TEXT_COLOR: COLORREF = COLORREF(0x00FF_FFFF);

/// 编辑窗口报给应用层的事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorEvent {
    /// 用户改了文字（打字、粘贴、删除、输入法上屏）；带全部文字。
    Changed(String),
    /// 按了 Enter（不在输入法组字中）。
    Submit,
    /// 按了 Esc（不在输入法组字中）。
    Cancel,
    /// 编辑窗口失去了焦点（用户点了别的窗口、按了 Alt+Tab）。
    FocusLost,
}

/// 编辑框的字体：与浮窗相同的字体名与逻辑字号，按浮窗的缩放比例换成像素。
#[derive(Debug, Clone, PartialEq)]
pub struct EditorFont {
    /// 字体名（与 Slint 的 ui-font 相同）。
    pub family: String,
    /// 字号，逻辑像素（浮窗的 f）。
    pub size: f64,
    /// 缩放比例（DPI ÷ 96）。
    pub scale: f64,
}

/// 处理函数的类型。
type Handler = Box<dyn FnMut(EditorEvent)>;

/// 每个编辑窗口在窗口过程里要用的状态。
struct EditorState {
    /// 事件处理函数。
    handler: Option<Handler>,
    /// 里面的 EDIT 控件。
    edit: HWND,
    /// 底色画刷（WM_CTLCOLOREDIT 与擦背景用）。
    brush: HBRUSH,
    /// 程序自己在设文字、收起窗口：这期间的 EN_CHANGE 与失活不报。
    quiet: bool,
}

thread_local! {
    /// 各编辑窗口的状态，以弹出窗口句柄的数值为键。
    static STATES: RefCell<HashMap<usize, EditorState>> = RefCell::new(HashMap::new());
}

/// 一个编辑窗口。建好时隐藏；丢弃时销毁窗口、字体与画刷。
pub struct ReplyEditor {
    /// 弹出窗口（属于浮窗窗口）。
    host: HWND,
    /// 里面的 EDIT 控件。
    edit: HWND,
    /// 底色画刷。
    brush: HBRUSH,
    /// 当前字体与它的参数；还没显示过时为 None。
    font: Option<(EditorFont, HFONT)>,
    /// 当前字体一行的高度（像素）。
    line_height: i32,
    /// 正在显示。
    shown: bool,
    /// 显示前的前台窗口；收起时按要求设回前台。
    return_to: Option<HWND>,
}

impl ReplyEditor {
    /// 在本线程上建一个隐藏的编辑窗口，属于 owner（浮窗窗口）：总在浮窗之上，随浮窗一起最小化与销毁。
    pub fn create(owner: HWND) -> Result<Self> {
        let class = window_class::ensure("EVEOPreview.ReplyEditor", Some(window_proc), HBRUSH::default())?;
        let title = wide("EVE-O Preview reply editor");
        // SAFETY: 类名与标题的缓冲区在调用期间有效；owner 是本线程的浮窗窗口。
        let host = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                PCWSTR(class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(owner),
                None,
                Some(window_class::instance()?),
                None,
            )?
        };
        // SAFETY: 弹出窗口刚建好、属于本线程；EDIT 是它的子窗口，随它一起销毁。
        let edit = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                PCWSTR::null(),
                WS_CHILD | WS_VISIBLE | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL),
                0,
                0,
                0,
                0,
                Some(host),
                Some(HMENU(EDIT_ID as *mut core::ffi::c_void)),
                Some(window_class::instance()?),
                None,
            )
        };
        let edit = match edit {
            Ok(edit) => edit,
            Err(error) => {
                // SAFETY: 弹出窗口由上面建立，只销毁这一次。
                let _ = unsafe { DestroyWindow(host) };
                return Err(error);
            }
        };
        // SAFETY: 建一个纯色画刷，Drop 时删除。
        let brush = unsafe { CreateSolidBrush(BACKGROUND) };
        // SAFETY: EDIT 属于本线程；上限按 UTF-16 单元计。
        unsafe { SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(MAX_CHARACTERS)), None) };
        // SAFETY: 子类过程是本模块的 extern "system" 函数，窗口销毁（WM_NCDESTROY）时拆除；
        // dwrefdata 是弹出窗口的句柄数值，子类过程用它找状态。装不上（几乎不会）时 Enter、Esc 没有作用，
        // 用户仍可点浮窗的其他地方收起编辑窗口，不必为此让整个功能失败。
        let _ = unsafe { SetWindowSubclass(edit, Some(subclass_proc), SUBCLASS_ID, host.0 as usize) };
        STATES.with(|s| {
            s.borrow_mut().insert(
                host.0 as usize,
                EditorState {
                    handler: None,
                    edit,
                    brush,
                    quiet: false,
                },
            )
        });
        Ok(Self {
            host,
            edit,
            brush,
            font: None,
            line_height: 0,
            shown: false,
            return_to: None,
        })
    }

    /// 设事件处理函数，替换之前的。处理函数在窗口过程里调用，里面不要同步地销毁这个编辑窗口。
    pub fn set_event_handler(&self, handler: impl FnMut(EditorEvent) + 'static) {
        state_of(self.host, |s| s.handler = Some(Box::new(handler)));
    }

    /// 是否正在显示。
    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// 弹出窗口的句柄（应用层判断前台是不是编辑窗口时用）。
    pub fn hwnd(&self) -> HWND {
        self.host
    }

    /// 显示在 area（输入条文字区域的屏幕矩形，物理像素）上，文字设为 text、光标在末尾，并拿到键盘焦点。
    /// padding 是 EDIT 的左内边距（物理像素，与 Slint 里的文字对齐）。已在显示时只更新位置与字体，不动文字。
    /// 返回是否成为了前台窗口（系统拒绝时编辑窗口仍显示，用户点它一下即可输入）。
    pub fn show(&mut self, area: (i32, i32, i32, i32), padding: i32, font: &EditorFont, text: &str) -> bool {
        self.set_font(font);
        if !self.shown {
            // 记下开始编辑前的前台窗口（通常是游戏），收起时可以还给它。前台已是自己时不记。
            // SAFETY: 只读。
            let foreground = unsafe { GetForegroundWindow() };
            self.return_to = (!foreground.is_invalid() && foreground != self.host).then_some(foreground);
            self.set_text(text);
        }
        self.place(area, padding);
        if !self.shown {
            self.shown = true;
            // SAFETY: 窗口属于本线程；置顶并显示（不在这里激活，激活走 activation 模块）。
            let _ = unsafe {
                SetWindowPos(
                    self.host,
                    Some(HWND_TOPMOST),
                    area.0,
                    area.1,
                    area.2,
                    area.3,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                )
            };
        }
        let foreground = activation::bring_forward(window_id(self.host));
        // SAFETY: EDIT 属于本线程；不在前台时 SetFocus 只是没有效果。
        let _ = unsafe { SetFocus(Some(self.edit)) };
        foreground
    }

    /// 跟着输入条移动或改尺寸（浮窗拖动、缩放、内容变化后调用）。没在显示时只记下，不显示。
    pub fn place(&mut self, area: (i32, i32, i32, i32), padding: i32) {
        let (x, y, width, height) = area;
        // SAFETY: 窗口属于本线程；不改层级、不激活，也不改变显隐。
        let _ = unsafe {
            SetWindowPos(
                self.host,
                None,
                x,
                y,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
        // EDIT 在弹出窗口里垂直居中，高度取一行字的高度；左边留 padding，右边留 2，光标不贴边。
        let line = self.line_height.clamp(1, height.max(1));
        let left = padding.clamp(0, width.max(0));
        // SAFETY: EDIT 属于本线程。
        let _ = unsafe {
            SetWindowPos(
                self.edit,
                None,
                left,
                (height - line) / 2,
                (width - left - 2).max(1),
                line,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }

    /// 只读：请求在途时编辑框不能改（设计第 8 节）。
    pub fn set_read_only(&self, read_only: bool) {
        // SAFETY: EDIT 属于本线程。
        unsafe {
            SendMessageW(
                self.edit,
                EM_SETREADONLY,
                Some(WPARAM(usize::from(read_only))),
                None,
            )
        };
    }

    /// 设文字并把光标放到末尾；不报 Changed（文字来自控制器）。
    pub fn set_text(&self, text: &str) {
        // 超过上限的部分截掉：SetWindowText 不受 EM_SETLIMITTEXT 限制。
        let units = limited_units(text);
        state_of(self.host, |s| s.quiet = true);
        // SAFETY: units 以 0 结尾，在调用期间有效。
        let _ = unsafe { SetWindowTextW(self.edit, PCWSTR(units.as_ptr())) };
        state_of(self.host, |s| s.quiet = false);
        let end = units.len().saturating_sub(1);
        // SAFETY: EDIT 属于本线程；起点与终点都是末尾。
        unsafe {
            SendMessageW(
                self.edit,
                EM_SETSEL,
                Some(WPARAM(end)),
                Some(LPARAM(end as isize)),
            )
        };
    }

    /// 当前的文字。
    pub fn text(&self) -> String {
        edit_text(self.edit)
    }

    /// 收起。return_focus 为真时把显示前的前台窗口设回前台（取消、成功后的 returnToGame）；
    /// 为假时不动焦点（因为失去焦点而收起，焦点已在别处）。收起期间的失活不报 FocusLost。
    pub fn hide(&mut self, return_focus: bool) {
        let return_to = self.return_to.take();
        if !self.shown {
            return;
        }
        self.shown = false;
        state_of(self.host, |s| s.quiet = true);
        // SAFETY: 窗口属于本线程。
        let _ = unsafe { ShowWindow(self.host, SW_HIDE) };
        state_of(self.host, |s| s.quiet = false);
        if return_focus
            && let Some(window) = return_to
            // SAFETY: 只读；窗口可能已关闭（游戏退出了），这时不设。
            && unsafe { IsWindow(Some(window)) }.as_bool()
        {
            // bring_forward 不分发消息：这里可能在别的窗口过程（热键、浮窗点击）的处理里。
            activation::bring_forward(window_id(window));
        }
    }

    /// 按字体参数换字体；参数没变时不重建。
    fn set_font(&mut self, font: &EditorFont) {
        if self.font.as_ref().is_some_and(|(current, _)| current == font) {
            return;
        }
        let pixels = (font.size * font.scale).round().max(1.0) as i32;
        let family = wide(&font.family);
        // SAFETY: 字体名以 0 结尾，在调用期间有效；负的高度表示字符高度（与 Slint 的字号同义）。
        let handle = unsafe {
            CreateFontW(
                -pixels,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                PCWSTR(family.as_ptr()),
            )
        };
        if handle.is_invalid() {
            return;
        }
        // SAFETY: EDIT 属于本线程；字体在 EDIT 用着期间不删，换下的旧字体在 EDIT 换上新字体之后再删。
        unsafe {
            SendMessageW(
                self.edit,
                WM_SETFONT,
                Some(WPARAM(handle.0 as usize)),
                Some(LPARAM(1)),
            )
        };
        if let Some((_, old)) = self.font.replace((font.clone(), handle)) {
            // SAFETY: 旧字体已不被 EDIT 使用。
            let _ = unsafe { DeleteObject(old.into()) };
        }
        self.line_height = line_height(self.edit, handle).unwrap_or(pixels + pixels / 3);
    }
}

impl Drop for ReplyEditor {
    fn drop(&mut self) {
        STATES.with(|s| s.borrow_mut().remove(&(self.host.0 as usize)));
        // SAFETY: 窗口由 create 建立，只销毁一次；EDIT 随它销毁，之后字体与画刷不再被用，可以删除。
        unsafe {
            let _ = DestroyWindow(self.host);
            if let Some((_, font)) = self.font.take() {
                let _ = DeleteObject(font.into());
            }
            let _ = DeleteObject(self.brush.into());
        }
    }
}

/// 字体一行的高度（像素）：取 TEXTMETRIC 的 tmHeight，EDIT 的单行高度就是它。
fn line_height(edit: HWND, font: HFONT) -> Option<i32> {
    // SAFETY: 取 EDIT 的设备上下文，选入字体量完后换回原来的对象并释放。
    unsafe {
        let dc: HDC = GetDC(Some(edit));
        if dc.is_invalid() {
            return None;
        }
        let previous = SelectObject(dc, font.into());
        let mut metrics = TEXTMETRICW::default();
        let ok = GetTextMetricsW(dc, &mut metrics).as_bool();
        SelectObject(dc, previous);
        ReleaseDC(Some(edit), dc);
        ok.then_some(metrics.tmHeight)
    }
}

/// text 的 UTF-16 单元，至多 MAX_CHARACTERS 个，以 0 结尾。按整个字符截断：
/// 上限正好落在一对代理项中间时连前一半也不要，免得编辑框里留下半个字符。
fn limited_units(text: &str) -> Vec<u16> {
    let mut units = Vec::with_capacity(text.len().min(MAX_CHARACTERS) + 1);
    let mut buffer = [0u16; 2];
    for character in text.chars() {
        let encoded = character.encode_utf16(&mut buffer);
        if units.len() + encoded.len() > MAX_CHARACTERS {
            break;
        }
        units.extend_from_slice(encoded);
    }
    units.push(0);
    units
}

/// EDIT 里的全部文字。
fn edit_text(edit: HWND) -> String {
    // SAFETY: 只读长度。
    let len = unsafe { GetWindowTextLengthW(edit) }.max(0) as usize;
    let mut buffer = vec![0u16; len + 1];
    // SAFETY: 缓冲区可写，长度如实给出（含结尾的 0）。
    let copied = unsafe { GetWindowTextW(edit, &mut buffer) }.max(0) as usize;
    from_wide(&buffer, copied)
}

/// 输入法是否正在组字（有未上屏的组字串）。组字中的 Enter、Esc 归输入法。
fn is_composing(edit: HWND) -> bool {
    // SAFETY: 窗口属于本线程；取到的输入上下文在下面释放；只查长度，不读内容。
    unsafe {
        let context = ImmGetContext(edit);
        if context.is_invalid() {
            return false;
        }
        let length = ImmGetCompositionStringW(context, GCS_COMPSTR, None, 0);
        let _ = ImmReleaseContext(edit, context);
        length > 0
    }
}

/// A 键的虚拟键码（字母键的虚拟键码就是大写字母的 ASCII 码）。
const VK_A: u16 = 0x41;
/// Ctrl+A 产生的字符（SOH）：单行 EDIT 用不上这个控制字符，全选已在按键消息里做了。
const CTRL_A_CHAR: usize = 0x01;

/// 这次按键是不是「全选」：A 键，Ctrl 按着，Alt 没按（Ctrl+Alt 是 AltGr，在一些键盘布局上用来打字符）。
fn is_select_all(vk: u16, ctrl: bool, alt: bool) -> bool {
    vk == VK_A && ctrl && !alt
}

/// 某个键现在是否按着。`GetKeyState` 读的是本线程消息队列里的状态，与正在处理的按键消息同步。
fn key_down(vk: u16) -> bool {
    // SAFETY: 只读本线程的键盘状态。
    unsafe { GetKeyState(i32::from(vk)) < 0 }
}

/// 弹出窗口的过程：EDIT 的通知、配色、擦背景与激活状态。
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND if (wparam.0 >> 16) as u32 & 0xFFFF == EN_CHANGE => {
            let edit = HWND(lparam.0 as *mut core::ffi::c_void);
            if state_of(hwnd, |s| s.quiet) == Some(false) {
                dispatch(hwnd, EditorEvent::Changed(edit_text(edit)));
            }
            return LRESULT(0);
        }
        // 可编辑与只读的 EDIT 分别发这两条：白字、#1F1F1F 底色。
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            if let Some(brush) = state_of(hwnd, |s| s.brush) {
                let dc = HDC(wparam.0 as *mut core::ffi::c_void);
                // SAFETY: dc 是系统给的、正在绘制 EDIT 的设备上下文。
                unsafe {
                    SetTextColor(dc, TEXT_COLOR);
                    SetBkColor(dc, BACKGROUND);
                }
                return LRESULT(brush.0 as isize);
            }
        }
        // EDIT 上下留出的地方也涂成底色。
        WM_ERASEBKGND => {
            if let Some(brush) = state_of(hwnd, |s| s.brush) {
                let dc = HDC(wparam.0 as *mut core::ffi::c_void);
                let mut rect = RECT::default();
                // SAFETY: 窗口属于本线程；dc 是系统给的擦背景用的设备上下文。
                unsafe {
                    let _ = GetClientRect(hwnd, &mut rect);
                    FillRect(dc, &rect, brush);
                }
                return LRESULT(1);
            }
        }
        // Alt+F4 等关闭请求：按取消处理，不交给默认过程（它会销毁窗口，而 ReplyEditor 还握着句柄）。
        WM_CLOSE => {
            dispatch(hwnd, EditorEvent::Cancel);
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                // 失活：用户点了别处。程序自己收起时 quiet 为真，不报。
                if state_of(hwnd, |s| s.quiet) == Some(false) {
                    dispatch(hwnd, EditorEvent::FocusLost);
                }
            } else if let Some(edit) = state_of(hwnd, |s| s.edit) {
                // 激活（包括用户点回编辑窗口）：焦点交给 EDIT。
                // SAFETY: EDIT 属于本线程。
                let _ = unsafe { SetFocus(Some(edit)) };
                return LRESULT(0);
            }
        }
        _ => {}
    }
    // SAFETY: 参数原样转交。
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// EDIT 的子类过程：截取 Enter 与 Esc（不在组字中时），补上 Ctrl+A 全选，吞掉对应的字符消息；其余原样转交。
/// data 是弹出窗口的句柄数值（SetWindowSubclass 的 dwrefdata）。
unsafe extern "system" fn subclass_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let host = HWND(data as *mut core::ffi::c_void);
    match message {
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            // Ctrl+A：旧版 EDIT 不认，这里选中全部文字；组字中不动，免得上屏时替换掉已有的文字。
            if is_select_all(vk, key_down(VK_CONTROL.0), key_down(VK_MENU.0)) && !is_composing(window) {
                // SAFETY: EDIT 属于本线程；EM_SETSEL 的 (0, -1) 表示选中全部。
                unsafe { SendMessageW(window, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1))) };
                return LRESULT(0);
            }
            let event = if vk == VK_RETURN.0 {
                Some(EditorEvent::Submit)
            } else if vk == VK_ESCAPE.0 {
                Some(EditorEvent::Cancel)
            } else {
                None
            };
            if let Some(event) = event
                && !is_composing(window)
            {
                dispatch(host, event);
                return LRESULT(0);
            }
        }
        // 回车（含 Ctrl+Enter 的换行符）与 Esc 的字符：单行 EDIT 不接受，交给它只会响一声。
        WM_CHAR if matches!(wparam.0, 0x0A | 0x0D | 0x1B) && !is_composing(window) => {
            return LRESULT(0);
        }
        // Ctrl+A 的字符：单行 EDIT 用不上，全选已在 WM_KEYDOWN 里做了，一律吞掉。
        WM_CHAR if wparam.0 == CTRL_A_CHAR => {
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            // SAFETY: 与 create 里同一窗口、同一过程与编号；窗口销毁前拆除。
            let _ = unsafe { RemoveWindowSubclass(window, Some(subclass_proc), SUBCLASS_ID) };
        }
        _ => {}
    }
    // SAFETY: 参数原样转交给下一层窗口过程。
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// 在窗口状态上执行 body；窗口不在表里（建窗口期间、已销毁）时返回 None。
fn state_of<R>(hwnd: HWND, body: impl FnOnce(&mut EditorState) -> R) -> Option<R> {
    STATES.with(|s| s.try_borrow_mut().ok()?.get_mut(&(hwnd.0 as usize)).map(body))
}

/// 调用窗口的处理函数。调用期间先把它从表里取出，处理函数里再收起窗口或换处理函数都不会重复借用；
/// 调用结束后窗口还在、且没有换上新的处理函数时放回去（同 panel 模块）。
fn dispatch(hwnd: HWND, event: EditorEvent) {
    let Some(Some(mut handler)) = state_of(hwnd, |s| s.handler.take()) else {
        return;
    };
    handler(event);
    state_of(hwnd, |s| {
        if s.handler.is_none() {
            s.handler = Some(handler);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 全选只认 Ctrl+A：没按 Ctrl、按着 Alt（AltGr）或别的键都不算。
    #[test]
    fn select_all_shortcut() {
        assert!(is_select_all(VK_A, true, false));
        assert!(!is_select_all(VK_A, false, false));
        assert!(!is_select_all(VK_A, true, true));
        assert!(!is_select_all(0x42, true, false));
    }
}
