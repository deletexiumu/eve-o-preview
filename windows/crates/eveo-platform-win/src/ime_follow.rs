// SPDX-License-Identifier: GPL-3.0-or-later
//
// 输入法候选框跟随（docs/design-ime-follow.md 第 4 节）。规则都在 eveo_core::ime_follow，这里负责系统调用。
//
// 做法：把用户最后一次单击的位置当作输入位置告诉系统，由各输入法自己把候选框摆过去。EVE 不做这件事，
// 所以候选框不显示，或者落在窗口的角落。只在 EVE 客户端位于前台时做，向它的默认 IME 窗口发三条系统消息：
// - WM_IME_SETCONTEXT：EVE 吞掉了它，系统以为游戏自己画候选框；补发一次就会显示。
// - WM_IME_CONTROL 的 IMC_SETCOMPOSITIONWINDOW 与 IMC_SETCANDIDATEPOS：组字位置与候选框的位置。
//   各输入法看的项目不同，两条都要发。消息带的指针由系统复制到对方进程，可以跨进程发。
// EVE 切到前台、文字框得到焦点时会再处理一遍输入法，所以隔一会儿要补发几次。重复发不会让候选框闪动。
// 默认 IME 窗口是系统建的窗口，不是游戏的；不注入、不读写游戏内存，也不向游戏发送键盘或鼠标输入。
//
// 线程 `eveo-ime-follow` 自带消息循环：客户端卡住时一次补发最多等 300 毫秒，不能放在画界面的主线程。
// WinEvent 回调（on_event）只记下「前台变了」，再给自己投递一条 WM_WAKE；处理都在消息循环的顶层做。这样做有两个原因：
// - 进程外回调在 GetMessageW 内部被调用，回调结束后 GetMessageW 不一定返回，要有一条消息把它叫醒；
// - 等待跨进程调用（SendMessageTimeoutW）时系统可能重入回调，回调里不碰 Follower 就不会二次借用。

//! 输入法候选框跟随 EVE 里的输入位置。

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Instant;

use eveo_core::geometry::{ScreenPoint, ScreenRect, nearest_screen};
use eveo_core::ime_follow::anchor::DRAG_THRESHOLD;
use eveo_core::ime_follow::timing::{CLICK_DELAYS, FOREGROUND_DELAYS};
use eveo_core::ime_follow::{ImeAnchorBook, RearmSchedule, default_anchor, ime_position, uses_ime};
use eveo_core::model::WindowId;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_FORCE_POSITION, CFS_POINT, COMPOSITIONFORM, ImmGetDefaultIMEWnd,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, GetKeyboardLayoutList, HKL, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, EnumWindows, GA_ROOT, GetAncestor,
    GetClassNameW, GetClientRect, GetCursorInfo, GetForegroundWindow, GetMessageW, GetSystemMetrics,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, KillTimer, MSG, PM_NOREMOVE, PeekMessageW,
    PostThreadMessageW, SM_SWAPBUTTON, SMTO_ABORTIFHUNG, SendMessageTimeoutW, SetTimer,
    WINEVENT_OUTOFCONTEXT, WM_APP, WM_IME_CONTROL, WM_IME_SETCONTEXT, WM_QUIT, WM_TIMER, WindowFromPoint,
};
use windows::core::BOOL;

use crate::discovery::{ClientFilter, is_client_window};
use crate::text::from_wide;
use crate::{hwnd, screens, window_id};

/// 叫醒消息循环处理队列的线程消息。
const WM_WAKE: u32 = WM_APP + 0x41;
/// 客户端在前台时读鼠标主键的间隔（毫秒）。系统定时器的精度约 15.6 毫秒，写 10 就是「每个节拍一次」。
const POLL_MS: u32 = 10;
/// 核对前台、清理与保活补发的间隔（毫秒）。
const HOUSEKEEP_MS: u32 = 2_000;
/// 每条消息的等待上限（毫秒）。
const SEND_TIMEOUT_MS: u32 = 100;
/// 补发时要求系统显示的部分：全部候选窗口（ISC_SHOWUIALLCANDIDATEWINDOW）。
const SHOW_ALL_CANDIDATES: isize = 0x0F;
/// 判定结果的缓存上限，超过就清空重来。
const CACHE_LIMIT: usize = 64;
/// `WM_IME_CONTROL` 的子命令：设候选框的位置（imm.h 的 IMC_SETCANDIDATEPOS，windows crate 没有收录）。
const IMC_SETCANDIDATEPOS: usize = 0x0008;
/// `WM_IME_CONTROL` 的子命令：设组字位置（imm.h 的 IMC_SETCOMPOSITIONWINDOW）。
const IMC_SETCOMPOSITIONWINDOW: usize = 0x000C;

/// 微信输入法候选窗的类名前缀；后面的渲染方式与版本号随它更新可能会变。
const WETYPE_CLASS_PREFIX: &str = "WeType.NativeCandidate.";

/// 跟随哪些窗口。
#[derive(Debug, Clone)]
pub struct ImeFollowOptions {
    /// 客户端的判定条件。
    pub filter: ClientFilter,
    /// 只处理中日韩键盘布局。探针关掉它：CI 的机器上只有英文布局。
    pub requires_ime_layout: bool,
}

impl Default for ImeFollowOptions {
    /// 正式使用的设置：真客户端，只处理中日韩键盘布局。
    fn default() -> Self {
        Self {
            filter: ClientFilter::default(),
            requires_ime_layout: true,
        }
    }
}

/// 值得记进日志的事。不含窗口标题、输入的文字等内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeFollowEvent {
    /// 第一次告诉系统这个客户端的输入位置；那次没送达的话，之后第一次送达时再报告一次。
    Positioned {
        /// 客户端窗口。
        window: WindowId,
        /// 是否送达（客户端以管理员运行而本工具不是时会被系统拦下）。
        delivered: bool,
    },
}

/// 运行中的候选框跟随。丢弃时停止线程、摘掉钩子。
pub struct ImeFollow {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
    events: mpsc::Receiver<ImeFollowEvent>,
}

impl ImeFollow {
    /// 启动线程并装上前台钩子。
    pub fn start(options: ImeFollowOptions) -> Result<Self, String> {
        let (event_tx, events) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
        let join = std::thread::Builder::new()
            .name("eveo-ime-follow".into())
            .spawn(move || run(options, event_tx, ready_tx))
            .map_err(|e| format!("启动候选框跟随线程失败：{e}"))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                join: Some(join),
                events,
            }),
            Ok(Err(message)) => {
                let _ = join.join();
                Err(message)
            }
            Err(_) => {
                let _ = join.join();
                Err("候选框跟随线程意外退出".into())
            }
        }
    }

    /// 取走线程报告的事件，按发生的顺序。
    pub fn drain(&self) -> Vec<ImeFollowEvent> {
        self.events.try_iter().collect()
    }
}

impl Drop for ImeFollow {
    fn drop(&mut self) {
        // SAFETY: 线程编号来自线程自己，消息队列在报告就绪前已建立。线程收到 WM_QUIT 后摘掉钩子并退出。
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        // 线程里最长的等待是一次补发的 300 毫秒，不会长时间卡住主线程。
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

thread_local! {
    /// 前台变过、还没处理。回调没有上下文参数，只能放在线程局部变量里。
    static FOREGROUND_CHANGED: Cell<bool> = const { Cell::new(false) };
}

/// WinEvent 回调：只做记号，记号由无变有时叫醒消息循环。
unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _window: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if !FOREGROUND_CHANGED.replace(true) {
        // SAFETY: 给本线程自己投递消息；投递失败（队列满）时由下一个定时器消息带动处理。
        let _ = unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_WAKE, WPARAM(0), LPARAM(0)) };
    }
}

/// 前台变化的钩子，丢弃时摘掉。只在安装它的线程上使用与丢弃。
struct EventHook(HWINEVENTHOOK);

impl EventHook {
    /// 注册全部进程的前台事件。不跳过本进程：切到自己的编辑窗口时要立即停手。
    fn install() -> Option<Self> {
        let event = EVENT_SYSTEM_FOREGROUND;
        // SAFETY: 回调是本模块的 extern "system" 函数；进程外钩子不注入 DLL，hmod 传 None。
        let hook =
            unsafe { SetWinEventHook(event, event, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT) };
        (!hook.is_invalid()).then_some(Self(hook))
    }
}

impl Drop for EventHook {
    fn drop(&mut self) {
        // SAFETY: 钩子由 install 在本线程注册，只摘一次。
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

/// 线程体：建消息队列、装前台钩子、报告就绪，然后跑消息循环直到 WM_QUIT。
fn run(
    options: ImeFollowOptions,
    events: mpsc::Sender<ImeFollowEvent>,
    ready: mpsc::Sender<Result<u32, String>>,
) {
    let mut msg = MSG::default();
    // SAFETY: msg 是本函数的局部变量；PM_NOREMOVE 只为让系统给本线程建消息队列。
    let _ = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE) };
    let Some(_foreground_hook) = EventHook::install() else {
        let _ = ready.send(Err("注册前台事件钩子失败".into()));
        return;
    };
    // SAFETY: 不绑窗口的线程定时器，WM_TIMER 投递到本线程的队列。
    let housekeeping = unsafe { SetTimer(None, 0, HOUSEKEEP_MS, None) };
    // 消息队列与钩子都好了就报告，主线程不必等下面的第一次核对。
    // SAFETY: 只读当前线程的编号。
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    let mut follower = Follower::new(options, events);
    // 启动时客户端可能已经在前台。
    follower.housekeep();
    loop {
        // SAFETY: msg 是局部变量；GetMessageW 在 WM_QUIT 时返回 0，出错时返回 -1。
        if unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 <= 0 {
            break;
        }
        // 线程消息（hwnd 为空）由这里处理；其余（系统组件在本线程建的隐藏窗口、定时器等）照常分发。
        match msg.message {
            WM_TIMER if msg.hwnd.is_invalid() && msg.wParam.0 == housekeeping => follower.housekeep(),
            WM_TIMER if msg.hwnd.is_invalid() && Some(msg.wParam.0) == follower.poll_timer => follower.poll(),
            WM_WAKE if msg.hwnd.is_invalid() => {}
            // SAFETY: msg 刚由 GetMessageW 填好。
            _ => unsafe {
                DispatchMessageW(&msg);
            },
        }
        // 不论被什么消息叫醒，都看一眼前台变过没有：处理期间重入的回调又可能做上记号。
        while FOREGROUND_CHANGED.take() {
            follower.sync_foreground();
        }
    }
    if housekeeping != 0 {
        // SAFETY: 定时器由本线程创建。
        let _ = unsafe { KillTimer(None, housekeeping) };
    }
}

/// 线程里的全部状态。
struct Follower {
    options: ImeFollowOptions,
    events: mpsc::Sender<ImeFollowEvent>,
    /// 单调时钟的起点。
    started: Instant,
    /// 窗口是不是客户端的判定结果，以（句柄数值，PID）为键：句柄被别的进程复用时不会认错。
    clients: HashMap<(usize, u32), bool>,
    /// 前台的客户端；前台不是客户端时为 `None`。
    foreground: Option<HWND>,
    /// 读鼠标的定时器；只在客户端位于前台时开着。
    poll_timer: Option<usize>,
    /// 上次读到的主键状态。
    was_down: bool,
    /// 这次按下时的指针；没有按着、或已判定为拖动时为 `None`。
    pressed: Option<Cursor>,
    /// 主键没按着时最近一次读到的指针是否显示；还没读过时为 `None`。
    idle_visible: Option<bool>,
    book: ImeAnchorBook,
    rearm: RearmSchedule,
    /// 前台客户端的键盘布局语言；用来发现打字途中切换了布局。
    language: u16,
    /// 微信输入法的窗口，不论是否显示。它第一次用到时才建。
    wetype_windows: Vec<HWND>,
    /// 用户在用微信输入法（它的候选窗在客户端里显示过）：屏幕底部的位置要另算，见 `ime_position`。
    /// 只看它在不在运行不够：装着它、用别的输入法的人很多。
    wetype: bool,
    /// 已经报告过的客户端，值是最近一次报告的是否送达。
    reported: HashMap<usize, bool>,
}

impl Follower {
    fn new(options: ImeFollowOptions, events: mpsc::Sender<ImeFollowEvent>) -> Self {
        Self {
            options,
            events,
            started: Instant::now(),
            clients: HashMap::new(),
            foreground: None,
            poll_timer: None,
            was_down: false,
            pressed: None,
            idle_visible: None,
            book: ImeAnchorBook::default(),
            rearm: RearmSchedule::default(),
            language: 0,
            wetype_windows: Vec::new(),
            wetype: false,
            reported: HashMap::new(),
        }
    }

    /// 启动以来的毫秒数。
    fn now(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    // ---- 前台与单击 ----

    /// 按此刻的前台窗口更新状态。换到另一个客户端时告诉系统输入位置，离开客户端时停掉一切。
    fn sync_foreground(&mut self) {
        // SAFETY: 只读。
        let window = unsafe { GetForegroundWindow() };
        let client = self.is_client(window).then_some(window);
        if client == self.foreground {
            return;
        }
        // 在两个客户端之间切换时鼠标一直在读，按到一半的单击不能丢：点后台客户端时前台正好在按着期间换过来。
        if self.foreground.is_none() || client.is_none() {
            self.book.cancel();
            self.was_down = false;
            self.pressed = None;
            self.idle_visible = None;
        }
        self.foreground = client;
        match client {
            Some(window) => {
                self.update_polling();
                self.refresh_wetype();
                self.language = keyboard_language(window);
                self.arm(window);
                let now = self.now();
                self.rearm.schedule(window_id(window), &FOREGROUND_DELAYS, now);
            }
            None => {
                self.stop_polling();
                self.rearm.clear();
            }
        }
    }

    /// 客户端在前台、且电脑上装有中日韩键盘布局时读鼠标，否则不读：不用输入法的用户没有任何开销。
    /// 看的是装了哪些布局，不是客户端此刻用哪个：先单击聊天框、再切到中文输入法是常见的顺序。
    fn update_polling(&mut self) {
        if self.foreground.is_some() && (!self.options.requires_ime_layout || has_ime_layout()) {
            self.start_polling();
        } else {
            self.stop_polling();
        }
    }

    /// 开始读鼠标。
    fn start_polling(&mut self) {
        if self.poll_timer.is_none() {
            // SAFETY: 不绑窗口的线程定时器。
            let timer = unsafe { SetTimer(None, 0, POLL_MS, None) };
            self.poll_timer = (timer != 0).then_some(timer);
        }
    }

    /// 停止读鼠标。
    fn stop_polling(&mut self) {
        if let Some(timer) = self.poll_timer.take() {
            // SAFETY: 定时器由本线程创建，只停一次。
            let _ = unsafe { KillTimer(None, timer) };
        }
    }

    /// 读一次鼠标主键，识别按下与松开；顺带处理到点的补发。
    fn poll(&mut self) {
        let Some(window) = self.foreground else {
            return;
        };
        let down = primary_button_down();
        let now = cursor();
        match (down, self.was_down, now) {
            // 按下。是否显示取按下之前那次读到的：游戏可能在按下的瞬间就藏起指针，这时读到的已经是隐藏的。
            (true, false, Some(at)) => {
                let from = Cursor {
                    point: at.point,
                    visible: self.idle_visible.unwrap_or(at.visible),
                };
                self.book.press(at.point);
                self.pressed = Some(from);
                self.cancel_if_dragged(&at);
            }
            // 按着：发现是拖动就放弃这次按下。
            (true, true, Some(at)) => self.cancel_if_dragged(&at),
            // 松开。先再判断一次拖动，两次读取之间可能刚移开或藏起。
            (false, true, Some(at)) => {
                self.cancel_if_dragged(&at);
                self.pressed = None;
                self.released(at.point);
            }
            // 没有变化，或取不到指针位置。
            _ => {}
        }
        if !down {
            self.idle_visible = now.map(|at| at.visible);
        }
        self.was_down = down;
        let now = self.now();
        if let Some(window) = self.rearm.take_due(now) {
            self.arm(hwnd(window));
        }
        self.watch_input_method(window);
    }

    /// 发现换了键盘布局，或微信输入法开始显示候选框时，立即重发一次，不等下一次保活。都只是读状态，开销很小。
    fn watch_input_method(&mut self, window: HWND) {
        let language = keyboard_language(window);
        let mut changed = language != self.language;
        self.language = language;
        // SAFETY: 只读窗口状态；句柄无效时返回 false。
        let visible = |&w: &HWND| unsafe { IsWindowVisible(w) }.as_bool();
        if !self.wetype && self.wetype_windows.iter().any(visible) {
            self.wetype = true;
            changed = true;
        }
        if changed {
            self.arm(window);
        }
    }

    /// 重新找微信输入法的窗口；它退出后不再按它的方式算位置。
    fn refresh_wetype(&mut self) {
        self.wetype_windows = windows_of(WETYPE_CLASS_PREFIX);
        self.wetype &= !self.wetype_windows.is_empty();
    }

    /// 从这次按下到 `at` 已经是拖动时，放弃这次按下；之后松开不会被记成单击。
    fn cancel_if_dragged(&mut self, at: &Cursor) {
        if self.pressed.is_some_and(|from| at.is_dragged_from(&from)) {
            self.book.cancel();
            self.pressed = None;
        }
    }

    /// 主键在 `point` 松开：按点下最上层的窗口归属，是客户端才交给锚点簿判断。
    fn released(&mut self, point: ScreenPoint) {
        let at = POINT {
            x: point.x as i32,
            y: point.y as i32,
        };
        // SAFETY: 只读；没有窗口时返回空句柄，GetAncestor 对空句柄也返回空。
        let window = unsafe { GetAncestor(WindowFromPoint(at), GA_ROOT) };
        let rect = client_rect(window).filter(|_| self.is_client(window));
        let Some(rect) = rect else {
            self.book.cancel();
            return;
        };
        let scale = nearest_screen(&screens::screens(), point).map_or(1.0, |s| s.scale);
        if self.book.release(point, window_id(window), rect, scale) {
            // 单击往往是在切换输入焦点，EVE 会随之再处理一次输入法的上下文。
            // 候选框正显示着时，这一次就会跟到新位置。
            self.arm(window);
            let now = self.now();
            self.rearm.schedule(window_id(window), &CLICK_DELAYS, now);
        }
    }

    /// 窗口是不是客户端；结果按句柄与 PID 缓存。
    fn is_client(&mut self, window: HWND) -> bool {
        let Some(pid) = window_process(window) else {
            return false;
        };
        if self.clients.len() > CACHE_LIMIT {
            self.clients.clear();
        }
        let filter = &self.options.filter;
        *self
            .clients
            .entry((window.0 as usize, pid))
            .or_insert_with(|| is_client_window(window, filter))
    }

    // ---- 告诉系统输入位置 ----

    /// 让系统为客户端显示候选框，并告诉它输入位置。前台已不是它、或它用的不是中日韩键盘布局时不发。
    fn arm(&mut self, window: HWND) {
        // SAFETY: 只读。
        if unsafe { GetForegroundWindow() } != window
            || (self.options.requires_ime_layout && !uses_ime(keyboard_language(window)))
        {
            return;
        }
        // SAFETY: 只取句柄；窗口没有默认 IME 窗口时返回空句柄。
        let ime = unsafe { ImmGetDefaultIMEWnd(window) };
        // 最小化时没有客户区，算不出位置。
        let (false, Some((composition, candidate))) = (ime.is_invalid(), self.forms(window)) else {
            return;
        };
        // 前一条没送达就不发后面的，免得对方卡住时等满三次。
        let delivered = send(ime, WM_IME_SETCONTEXT, 1, SHOW_ALL_CANDIDATES)
            && send(
                ime,
                WM_IME_CONTROL,
                IMC_SETCOMPOSITIONWINDOW,
                (&raw const composition) as isize,
            )
            && send(
                ime,
                WM_IME_CONTROL,
                IMC_SETCANDIDATEPOS,
                (&raw const candidate) as isize,
            );
        // 第一次的结果要报告；客户端加载时会没空应答，之后重发成功的也报告一次，免得日志里只有失败。
        let before = self.reported.get(&(window.0 as usize)).copied();
        if before.is_none() || (before == Some(false) && delivered) {
            self.reported.insert(window.0 as usize, delivered);
            let window = window_id(window);
            // 接收端已丢弃（正在停止）时不管。
            let _ = self.events.send(ImeFollowEvent::Positioned { window, delivered });
        }
    }

    /// 按锚点算出两条消息的内容，坐标是客户端窗口自己的客户区坐标。没有显示器或窗口已最小化时返回 `None`。
    fn forms(&self, window: HWND) -> Option<(COMPOSITIONFORM, CANDIDATEFORM)> {
        let client = client_rect(window)?;
        let screens = screens::screens();
        // 没有单击过时用默认位置，它的边距要按窗口所在显示器的缩放算。
        let anchor = match self.book.resolve(window_id(window), client) {
            Some(anchor) => anchor,
            None => default_anchor(client, nearest_screen(&screens, client.center())?.scale),
        };
        let screen = nearest_screen(&screens, anchor)?;
        let position = ime_position(anchor, screen.visible_frame, screen.scale, self.wetype);
        // 客户端可能不是按物理像素计坐标的（DPI 感知方式不同），要换算成它自己的单位。
        let unit = client_unit(window, client);
        let convert = |x: f64, y: f64| POINT {
            x: ((x - client.x) * unit).round() as i32,
            y: ((y - client.y) * unit).round() as i32,
        };
        let exclude = position.exclude;
        let (top_left, bottom_right) = (
            convert(exclude.min_x(), exclude.min_y()),
            convert(exclude.max_x(), exclude.max_y()),
        );
        let composition = COMPOSITIONFORM {
            dwStyle: CFS_POINT | CFS_FORCE_POSITION,
            ptCurrentPos: convert(position.composition.x, position.composition.y),
            rcArea: RECT::default(),
        };
        let candidate = CANDIDATEFORM {
            dwIndex: 0,
            dwStyle: CFS_EXCLUDE,
            ptCurrentPos: convert(position.candidate.x, position.candidate.y),
            rcArea: RECT {
                left: top_left.x,
                top: top_left.y,
                right: bottom_right.x,
                bottom: bottom_right.y,
            },
        };
        Some((composition, candidate))
    }

    /// 定时的核对：前台、已关闭的客户端；客户端在前台时保活补发一次。
    fn housekeep(&mut self) {
        // 前台事件可能丢（例如锁屏期间）。
        self.sync_foreground();
        // SAFETY: 只读；句柄无效时返回 false。
        let alive = |raw: usize| unsafe { IsWindow(Some(HWND(raw as *mut _))) }.as_bool();
        self.book.retain(|id| alive(id.0 as usize));
        self.reported.retain(|&raw, _| alive(raw));
        if let Some(window) = self.foreground {
            self.update_polling();
            self.refresh_wetype();
            // 窗口移到了屏幕底部这类变化，靠这一次跟上。
            self.arm(window);
        }
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        self.stop_polling();
    }
}

// ---- 系统调用的小包装 ----

/// 向 `target` 发一条消息并等它处理完，返回是否送达。对方卡住时最多等 100 毫秒。
///
/// `lparam` 是指针时，只能是系统会跨进程复制内容的消息（这里是 `WM_IME_CONTROL` 的两个设置命令）；
/// 指向的内容在调用期间有效即可，超时后系统也不会再读它。
fn send(target: HWND, message: u32, wparam: usize, lparam: isize) -> bool {
    // SAFETY: 句柄无效时调用失败；指针参数的要求见上，调用方都满足。
    let result = unsafe {
        SendMessageTimeoutW(
            target,
            message,
            WPARAM(wparam),
            LPARAM(lparam),
            SMTO_ABORTIFHUNG,
            SEND_TIMEOUT_MS,
            None,
        )
    };
    result.0 != 0
}

/// 窗口自己的坐标单位与物理像素之比。DPI 感知方式与本工具相同（按显示器感知）的窗口是 1；
/// 不感知 DPI 的窗口在 150% 的显示器上，自己以为的客户区只有实际的三分之二。
fn client_unit(window: HWND, physical: ScreenRect) -> f64 {
    let mut rect = RECT::default();
    // SAFETY: 只在读客户区的这一刻换成窗口的 DPI 感知方式，随即换回；窗口无效时返回空的上下文，切换失败也只是比值为 1。
    let read = unsafe {
        let previous = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(window));
        let read = GetClientRect(window, &mut rect);
        if !previous.0.is_null() {
            SetThreadDpiAwarenessContext(previous);
        }
        read
    };
    let unit = f64::from(rect.right) / physical.width;
    // 取整带来的细微差别不算。
    if read.is_err() || unit <= 0.0 || (unit - 1.0).abs() < 0.01 {
        1.0
    } else {
        unit
    }
}

/// 鼠标主键此刻是不是按着。`GetAsyncKeyState` 报告物理键，左右键交换时主键是右键。
fn primary_button_down() -> bool {
    // SAFETY: 只读系统设置与按键状态；最高位为 1 表示按着。
    unsafe {
        let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        GetAsyncKeyState(i32::from(key.0)) < 0
    }
}

/// 某一刻的鼠标指针。
#[derive(Debug, Clone, Copy)]
struct Cursor {
    /// 位置（物理像素）。
    point: ScreenPoint,
    /// 是否显示着。
    visible: bool,
}

impl Cursor {
    /// 从按下时的 `from` 到现在是不是在拖动。
    ///
    /// 只比较按下与松开两点不够：转视角时游戏可以藏起指针、松开时再放回原处，两点就重合了。
    /// 所以按着的期间一旦移开过、或指针由显示变为隐藏，就算拖动。门槛取 Core 的两倍，
    /// 缩放到 200% 的屏幕上也不会比 Core 更严；移开后停在外面的情形由 Core 在松开时判断。
    fn is_dragged_from(&self, from: &Cursor) -> bool {
        (self.point.x - from.point.x).abs() > DRAG_THRESHOLD * 2.0
            || (self.point.y - from.point.y).abs() > DRAG_THRESHOLD * 2.0
            || (from.visible && !self.visible)
    }
}

/// 此刻的指针；取不到（例如切到了安全桌面）时返回 `None`。
fn cursor() -> Option<Cursor> {
    let mut info = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: info 的 cbSize 已填好。
    unsafe { GetCursorInfo(&mut info) }.ok()?;
    Some(Cursor {
        point: ScreenPoint::new(f64::from(info.ptScreenPos.x), f64::from(info.ptScreenPos.y)),
        // ShowCursor(FALSE) 清掉 CURSOR_SHOWING；SetCursor(NULL) 不清，只是没有指针图形。两种都算隐藏。
        visible: info.flags.0 & CURSOR_SHOWING.0 != 0 && !info.hCursor.is_invalid(),
    })
}

/// 窗口客户区的屏幕矩形；窗口不存在或已最小化（客户区为空）时返回 `None`。
fn client_rect(window: HWND) -> Option<ScreenRect> {
    let mut rect = RECT::default();
    // SAFETY: rect 是有效的输出位置；句柄无效时返回错误。
    unsafe { GetClientRect(window, &mut rect) }.ok()?;
    let mut origin = POINT::default();
    // SAFETY: origin 是有效的输入输出位置。
    if !unsafe { ClientToScreen(window, &mut origin) }.as_bool() {
        return None;
    }
    let rect = ScreenRect::new(
        f64::from(origin.x),
        f64::from(origin.y),
        f64::from(rect.right),
        f64::from(rect.bottom),
    );
    (!rect.is_empty()).then_some(rect)
}

/// 窗口所属进程的 PID；窗口已不存在时返回 `None`。
fn window_process(window: HWND) -> Option<u32> {
    if window.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: pid 是有效的输出位置；窗口无效时返回 0。
    let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    (thread != 0 && pid != 0).then_some(pid)
}

/// 窗口所在线程的键盘布局语言（LANGID）。
fn keyboard_language(window: HWND) -> u16 {
    // SAFETY: 只读；键盘布局句柄的低 16 位是语言。
    let layout = unsafe { GetKeyboardLayout(GetWindowThreadProcessId(window, None)) };
    (layout.0 as usize & 0xFFFF) as u16
}

/// 当前用户装的键盘布局里有没有中日韩的。
fn has_ime_layout() -> bool {
    let mut layouts = [HKL::default(); 64];
    // SAFETY: 缓冲区在调用期间有效，长度由切片给出；返回写入的个数。
    let count = unsafe { GetKeyboardLayoutList(Some(&mut layouts)) }.max(0) as usize;
    layouts
        .iter()
        .take(count)
        .any(|layout| uses_ime((layout.0 as usize & 0xFFFF) as u16))
}

/// 类名以 `prefix` 开头的顶层窗口，不论是否显示。
fn windows_of(prefix: &str) -> Vec<HWND> {
    /// 要找的前缀与结果。
    struct Search<'a> {
        prefix: &'a str,
        found: Vec<HWND>,
    }
    /// EnumWindows 的回调：比对类名。
    unsafe extern "system" fn visit(window: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam 是 windows_of 传来的 &mut Search，EnumWindows 返回前一直有效。
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut buffer = [0u16; 256];
        // SAFETY: 缓冲区在调用期间有效，长度由切片给出。
        let len = unsafe { GetClassNameW(window, &mut buffer) };
        if from_wide(&buffer, len.max(0) as usize).starts_with(search.prefix) {
            search.found.push(window);
        }
        true.into()
    }
    let mut search = Search {
        prefix,
        found: Vec::new(),
    };
    // SAFETY: lparam 指向 search，回调只在 EnumWindows 返回前同步调用。
    let _ = unsafe { EnumWindows(Some(visit), LPARAM((&raw mut search) as isize)) };
    search.found
}
