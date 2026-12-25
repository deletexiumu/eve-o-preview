// SPDX-License-Identifier: GPL-3.0-or-later
//
// 输入法候选框跟随（docs/design-ime-follow.md 第 4 节）。规则都在 eveo_core::ime_follow，这里负责系统调用。
//
// 做两件事，都只在 EVE 客户端位于前台时做：
// - 让候选框显示：EVE 吞掉了 WM_IME_SETCONTEXT，系统以为游戏自己画候选框。向客户端的默认 IME 窗口补发一次
//   WM_IME_SETCONTEXT 就会显示。EVE 切到前台后会再处理一遍焦点，所以隔一会儿要补发几次。
// - 移动候选框：记住用户最后一次单击的位置，候选窗一有动静就移到旁边。微信输入法每次按键都把候选窗放回原处，
//   所以要在毫秒级内跟上，不能放在会被界面绘制占住的主线程。
// 不注入、不读写游戏内存，也不向游戏发送键盘或鼠标输入。
//
// 线程 `eveo-ime-follow` 自带消息循环。WinEvent 回调（on_event）只把事件放进队列，再给自己投递一条 WM_WAKE；
// 处理都在消息循环的顶层做。这样做有两个原因：
// - 进程外回调在 GetMessageW 内部被调用，回调结束后 GetMessageW 不一定返回，要有一条消息把它叫醒；
// - 等待跨进程调用（SendMessageTimeoutW）时系统可能重入回调，回调里不碰 Follower 就不会二次借用。

//! 输入法候选框跟随 EVE 里的输入位置。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Instant;

use eveo_core::geometry::{ScreenPoint, ScreenRect, ScreenSize, nearest_screen};
use eveo_core::ime_follow::anchor::DRAG_THRESHOLD;
use eveo_core::ime_follow::timing::{CLICK_DELAYS, FOREGROUND_DELAYS, MovePermit};
use eveo_core::ime_follow::{
    ImeAnchorBook, MoveGuard, RearmSchedule, candidate_area, candidate_origin, uses_ime,
};
use eveo_core::model::WindowId;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, GetKeyboardLayoutList, HKL, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DispatchMessageW, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW,
    EVENT_SYSTEM_FOREGROUND, EnumWindows, GA_ROOT, GetAncestor, GetClassNameW, GetClientRect, GetCursorInfo,
    GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId, IsWindow,
    IsWindowVisible, KillTimer, MSG, OBJID_WINDOW, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    SM_SWAPBUTTON, SMTO_ABORTIFHUNG, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SendMessageTimeoutW, SetTimer, SetWindowPos, WINEVENT_OUTOFCONTEXT, WM_APP, WM_IME_SETCONTEXT, WM_QUIT,
    WM_TIMER, WindowFromPoint,
};
use windows::core::BOOL;

use crate::discovery::{ClientFilter, is_client_window};
use crate::text::from_wide;
use crate::{hwnd, screens, window_id};

/// 叫醒消息循环处理队列的线程消息。
const WM_WAKE: u32 = WM_APP + 0x41;
/// 客户端在前台时读鼠标主键的间隔（毫秒）。系统定时器的精度约 15.6 毫秒，写 10 就是「每个节拍一次」。
const POLL_MS: u32 = 10;
/// 找候选窗、清理与保活补发的间隔（毫秒）。
const HOUSEKEEP_MS: u32 = 2_000;
/// 补发消息的等待上限（毫秒）。
const SEND_TIMEOUT_MS: u32 = 100;
/// 补发时要求系统显示的部分：全部候选窗口（ISC_SHOWUIALLCANDIDATEWINDOW）。
const SHOW_ALL_CANDIDATES: isize = 0x0F;
/// 判定结果的缓存上限，超过就清空重来。
const CACHE_LIMIT: usize = 64;
/// 位置误差在这么多像素内就算已经到位。
const POSITION_TOLERANCE: i32 = 1;

/// 认哪些窗口。探针用自己的类名，免得与这台电脑上真的输入法混在一起。
#[derive(Debug, Clone)]
pub struct ImeFollowOptions {
    /// 客户端的判定条件。
    pub filter: ClientFilter,
    /// 候选窗的类名前缀。
    pub candidate_prefix: String,
    /// 阴影窗的类名前缀；比候选窗的前缀更长，先比较。
    pub shadow_prefix: String,
    /// 只在装有中日韩键盘布局的电脑上工作。探针关掉它：CI 的机器上只有英文布局。
    pub requires_ime_layout: bool,
}

impl Default for ImeFollowOptions {
    /// 微信输入法 3.x：候选窗 `WeType.NativeCandidate.Direct2D.v2`，阴影窗 `WeType.NativeCandidate.Decoration.v2`。
    /// 只比前缀，后面的渲染方式与版本号随输入法更新可能会变。
    fn default() -> Self {
        Self {
            filter: ClientFilter::default(),
            candidate_prefix: "WeType.NativeCandidate.".to_owned(),
            shadow_prefix: "WeType.NativeCandidate.Decoration.".to_owned(),
            requires_ime_layout: true,
        }
    }
}

/// 值得记进日志的事。不含窗口标题、输入的文字等内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeFollowEvent {
    /// 找到候选窗，开始监听它所在的进程。
    Attached {
        /// 输入法进程的 PID。
        pid: u32,
    },
    /// 第一次向这个客户端补发「显示候选框」；那次没送达的话，之后第一次送达时再报告一次。
    Shown {
        /// 客户端窗口。
        window: WindowId,
        /// 是否送达（客户端以管理员运行而本工具不是时会被系统拦下）。
        delivered: bool,
    },
    /// 第一次在这个客户端里移动候选框。
    Moved {
        /// 客户端窗口。
        window: WindowId,
    },
    /// 移动过于频繁，像是有别的程序也在移动候选框，停一会儿。
    Contention,
}

/// 运行中的候选框跟随。丢弃时停止线程、摘掉全部钩子。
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
        // 线程里最长的等待是一次补发的 100 毫秒，不会长时间卡住主线程。
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// 回调放进队列的事件。
#[derive(Debug, Clone, Copy)]
enum Pending {
    /// 前台窗口变了。
    Foreground,
    /// 输入法进程的某个窗口显示了（句柄的数值）。
    Shown(usize),
    /// 输入法进程的某个窗口移动了（句柄的数值）。
    Moved(usize),
}

thread_local! {
    /// 本线程收到、还没处理的事件。回调没有上下文参数，只能放在线程局部变量里。
    static PENDING: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
}

/// WinEvent 回调：只入队，队列由空变为非空时叫醒消息循环。
unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let pending = match event {
        EVENT_SYSTEM_FOREGROUND => Pending::Foreground,
        // 只要窗口本身的事件，光标、滚动条等对象的不要。
        _ if id_object != OBJID_WINDOW.0 || id_child != 0 => return,
        EVENT_OBJECT_SHOW => Pending::Shown(window.0 as usize),
        EVENT_OBJECT_LOCATIONCHANGE => Pending::Moved(window.0 as usize),
        _ => return,
    };
    let was_empty = PENDING.with(|p| {
        let mut queue = p.borrow_mut();
        let empty = queue.is_empty();
        queue.push(pending);
        empty
    });
    if was_empty {
        // SAFETY: 给本线程自己投递消息；投递失败（队列满）时由下一个定时器消息带动处理。
        let _ = unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_WAKE, WPARAM(0), LPARAM(0)) };
    }
}

/// 一个 WinEvent 钩子，丢弃时摘掉。只在安装它的线程上使用与丢弃。
struct EventHook(HWINEVENTHOOK);

impl EventHook {
    /// 注册一段事件；`pid` 为 0 表示全部进程。不跳过本进程：切到自己的编辑窗口时要立即停手。
    fn install(first: u32, last: u32, pid: u32) -> Option<Self> {
        // SAFETY: 回调是本模块的 extern "system" 函数；进程外钩子不注入 DLL，hmod 传 None。
        let hook =
            unsafe { SetWinEventHook(first, last, None, Some(on_event), pid, 0, WINEVENT_OUTOFCONTEXT) };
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
    let Some(_foreground_hook) = EventHook::install(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0)
    else {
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
        // 不论被什么消息叫醒，都把队列处理完：处理期间重入的回调又可能放进新事件。
        loop {
            let pending = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
            if pending.is_empty() {
                break;
            }
            follower.handle(&pending);
        }
    }
    if housekeeping != 0 {
        // SAFETY: 定时器由本线程创建。
        let _ = unsafe { KillTimer(None, housekeeping) };
    }
}

/// 找到的候选窗与阴影窗。
struct Candidate {
    /// 候选窗。
    window: HWND,
    /// 阴影窗；有的版本没有。
    shadow: Option<HWND>,
    /// 所属进程。
    pid: u32,
    /// 这个进程的窗口事件钩子。
    _hook: Option<EventHook>,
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
    guard: MoveGuard,
    candidate: Option<Candidate>,
    /// 已经报告过「补发」的客户端，值是最近一次报告的是否送达。
    reported_shown: HashMap<usize, bool>,
    /// 已经报告过「第一次移动」的客户端。
    reported_moved: HashSet<usize>,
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
            guard: MoveGuard::default(),
            candidate: None,
            reported_shown: HashMap::new(),
            reported_moved: HashSet::new(),
        }
    }

    /// 启动以来的毫秒数。
    fn now(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// 报告一件事。接收端已丢弃（正在停止）时不管。
    fn report(&self, event: ImeFollowEvent) {
        let _ = self.events.send(event);
    }

    // ---- 前台与单击 ----

    /// 处理回调放进队列的事件。一批里有多个候选窗事件时只移动一次。
    fn handle(&mut self, pending: &[Pending]) {
        if pending.iter().any(|p| matches!(p, Pending::Foreground)) {
            self.sync_foreground();
        }
        let mut wanted = false;
        for event in pending {
            match *event {
                Pending::Foreground => {}
                Pending::Shown(raw) | Pending::Moved(raw) if self.is_known(raw) => wanted = true,
                // 输入法在同一个进程里重建了候选窗，或同类的另一个窗口显示了：重新认一遍，不等下一次定时核对。
                Pending::Shown(raw)
                    if class_name(HWND(raw as *mut _)).starts_with(&self.options.candidate_prefix) =>
                {
                    self.find_candidate();
                    wanted = true;
                }
                Pending::Shown(_) | Pending::Moved(_) => {}
            }
        }
        if wanted {
            self.place();
        }
    }

    /// 是不是已经认下的候选窗或阴影窗。
    fn is_known(&self, raw: usize) -> bool {
        self.candidate
            .as_ref()
            .is_some_and(|c| raw == c.window.0 as usize || c.shadow.is_some_and(|s| raw == s.0 as usize))
    }

    /// 按此刻的前台窗口更新状态。换到另一个客户端时补发「显示候选框」，离开客户端时停掉一切。
    fn sync_foreground(&mut self) {
        // SAFETY: 只读。
        let window = unsafe { GetForegroundWindow() };
        let client = self.is_client(window).then_some(window);
        if client == self.foreground {
            return;
        }
        self.foreground = client;
        self.book.cancel();
        self.was_down = false;
        self.pressed = None;
        self.idle_visible = None;
        match client {
            Some(window) => {
                self.update_polling();
                self.refresh_candidate();
                self.show(window);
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
        if self.foreground.is_none() {
            return;
        }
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
            self.show(hwnd(window));
        }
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
            self.show(window);
            let now = self.now();
            self.rearm.schedule(window_id(window), &CLICK_DELAYS, now);
            // 候选框正显示着时，立即跟到新位置。
            self.place();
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

    // ---- 让候选框显示 ----

    /// 让系统为客户端显示候选框。候选框已经显示、或客户端用的不是中日韩键盘布局时不发。
    fn show(&mut self, window: HWND) {
        // SAFETY: 只读。
        if unsafe { GetForegroundWindow() } != window || !uses_ime(keyboard_language(window)) {
            return;
        }
        if self.candidate.as_ref().is_some_and(|c| is_visible(c.window)) {
            return;
        }
        // SAFETY: 只取句柄；窗口没有默认 IME 窗口时返回空句柄。
        let ime = unsafe { ImmGetDefaultIMEWnd(window) };
        if ime.is_invalid() {
            return;
        }
        // SAFETY: 这条消息不带指针，可以跨进程发；对方卡住时最多等 100 毫秒。
        let result = unsafe {
            SendMessageTimeoutW(
                ime,
                WM_IME_SETCONTEXT,
                WPARAM(1),
                LPARAM(SHOW_ALL_CANDIDATES),
                SMTO_ABORTIFHUNG,
                SEND_TIMEOUT_MS,
                None,
            )
        };
        // 第一次的结果要报告；客户端加载时会没空应答，之后重发成功的也报告一次，免得日志里只有失败。
        let delivered = result.0 != 0;
        let before = self.reported_shown.get(&(window.0 as usize)).copied();
        if before.is_none() || (before == Some(false) && delivered) {
            self.reported_shown.insert(window.0 as usize, delivered);
            self.report(ImeFollowEvent::Shown {
                window: window_id(window),
                delivered,
            });
        }
    }

    // ---- 候选窗 ----

    /// 定时的核对：前台、候选窗、已关闭的客户端；客户端在前台时保活补发一次。
    fn housekeep(&mut self) {
        // 前台事件可能丢（例如锁屏期间）。
        self.sync_foreground();
        // SAFETY: 只读；句柄无效时返回 false。
        let alive = |raw: usize| unsafe { IsWindow(Some(HWND(raw as *mut _))) }.as_bool();
        self.book.retain(|id| alive(id.0 as usize));
        self.reported_shown.retain(|&raw, _| alive(raw));
        self.reported_moved.retain(|&raw| alive(raw));
        // 以下只在客户端位于前台时做，平时不枚举窗口。
        if let Some(window) = self.foreground {
            self.update_polling();
            self.refresh_candidate();
            self.show(window);
            // 候选窗可能是刚认出来的；已经到位时什么也不会发生。
            self.place();
        }
    }

    /// 找候选窗与阴影窗；候选窗换了进程（输入法重启、升级）时重新装钩子。
    fn refresh_candidate(&mut self) {
        // 现有的仍然有效就不重新枚举。阴影窗可能晚于候选窗出现，没有它时继续找。
        if self
            .candidate
            .as_ref()
            .is_some_and(|c| c.shadow.is_some() && self.is_candidate_intact(c))
        {
            return;
        }
        self.find_candidate();
    }

    /// 枚举顶层窗口，认出候选窗与阴影窗。同类的窗口不止一个时，优先取正显示着的。
    fn find_candidate(&mut self) {
        let (mut window, mut shadow) = (None, None);
        for handle in all_windows() {
            let class = class_name(handle);
            let slot = if class.starts_with(&self.options.shadow_prefix) {
                &mut shadow
            } else if class.starts_with(&self.options.candidate_prefix) {
                &mut window
            } else {
                continue;
            };
            if slot.is_none_or(|kept| !is_visible(kept) && is_visible(handle)) {
                *slot = Some(handle);
            }
        }
        let Some((window, pid)) = window.and_then(|w| Some((w, window_process(w)?))) else {
            self.candidate = None;
            return;
        };
        if let Some(current) = &mut self.candidate
            && current.pid == pid
        {
            // 同一个进程：钩子还有效，只更新句柄。
            current.window = window;
            current.shadow = shadow;
            return;
        }
        // 先丢掉旧的（摘掉旧进程的钩子），再装新的。
        self.candidate = None;
        self.candidate = Some(Candidate {
            window,
            shadow,
            pid,
            _hook: EventHook::install(EVENT_OBJECT_SHOW, EVENT_OBJECT_LOCATIONCHANGE, pid),
        });
        self.report(ImeFollowEvent::Attached { pid });
    }

    /// 候选窗与阴影窗的句柄是否仍指向原来的窗口：句柄可能已被别的窗口复用，移动之前必须核对。
    fn is_candidate_intact(&self, candidate: &Candidate) -> bool {
        let same = |window: HWND| {
            window_process(window) == Some(candidate.pid)
                && class_name(window).starts_with(&self.options.candidate_prefix)
        };
        same(candidate.window) && candidate.shadow.is_none_or(same)
    }

    /// 把候选框移到锚点旁边。已经在那里、没有锚点、前台不是客户端时什么也不做。
    fn place(&mut self) {
        // SAFETY: 只读。
        let window = unsafe { GetForegroundWindow() };
        if self.foreground != Some(window) {
            return;
        }
        if !self
            .candidate
            .as_ref()
            .is_some_and(|c| self.is_candidate_intact(c))
        {
            self.refresh_candidate();
        }
        let Some(candidate) = &self.candidate else {
            return;
        };
        if !is_visible(candidate.window) {
            return;
        }
        let (Some(rect), Some(current)) = (client_rect(window), window_rect(candidate.window)) else {
            return;
        };
        let Some(anchor) = self.book.resolve(window_id(window), rect) else {
            return;
        };
        let size = ScreenSize::new(
            f64::from(current.right - current.left),
            f64::from(current.bottom - current.top),
        );
        if size.width <= 0.0 || size.height <= 0.0 {
            return;
        }
        let screens = screens::screens();
        let Some(area) = candidate_area(anchor, rect, &screens) else {
            return;
        };
        let scale = nearest_screen(&screens, anchor).map_or(1.0, |s| s.scale);
        let origin = candidate_origin(anchor, size, area, scale);
        let target = (origin.x.round() as i32, origin.y.round() as i32);
        // 阴影窗比候选窗大一圈，居中垫在下面。按尺寸差算而不是按两窗此刻的位置差算：输入法正在逐个移动它们，
        // 位置差是瞬时值，照它算阴影会越漂越远。
        let shadow = candidate
            .shadow
            .filter(|&s| is_visible(s))
            .and_then(|s| Some((s, window_rect(s)?)))
            .map(|(handle, r)| {
                let dx = ((r.right - r.left) - (current.right - current.left)) / 2;
                let dy = ((r.bottom - r.top) - (current.bottom - current.top)) / 2;
                (handle, r, (target.0 - dx, target.1 - dy))
            });
        // 自己移动后也会收到位置事件，走到这里发现已经到位，循环就此停住。
        let shadow_moves = shadow.filter(|(_, r, to)| !is_at(r, *to));
        let window_moves = !is_at(&current, target);
        if !window_moves && shadow_moves.is_none() {
            return;
        }
        match self.guard.request(self.now()) {
            MovePermit::Allowed => {}
            MovePermit::JustPaused => {
                self.report(ImeFollowEvent::Contention);
                return;
            }
            MovePermit::Paused => return,
        }
        if let Some((handle, _, to)) = shadow_moves {
            move_window(handle, to);
        }
        if window_moves {
            move_window(candidate.window, target);
        }
        if self.reported_moved.insert(window.0 as usize) {
            self.report(ImeFollowEvent::Moved {
                window: window_id(window),
            });
        }
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        self.stop_polling();
    }
}

// ---- 系统调用的小包装 ----

/// 窗口是否可见。
fn is_visible(window: HWND) -> bool {
    // SAFETY: 只读窗口状态；句柄无效时返回 false。
    unsafe { IsWindowVisible(window) }.as_bool()
}

/// 移动窗口，不改大小、层级与激活状态。异步：输入法卡住时不等它。
fn move_window(window: HWND, to: (i32, i32)) {
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    // SAFETY: 句柄刚核对过；窗口恰好在此时销毁的话调用失败，没有别的影响。
    let _ = unsafe { SetWindowPos(window, None, to.0, to.1, 0, 0, flags) };
}

/// 窗口左上角是否已在目标位置。
fn is_at(rect: &RECT, to: (i32, i32)) -> bool {
    (rect.left - to.0).abs() <= POSITION_TOLERANCE && (rect.top - to.1).abs() <= POSITION_TOLERANCE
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

/// 窗口的屏幕矩形。
fn window_rect(window: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: rect 是有效的输出位置；句柄无效时返回错误。
    unsafe { GetWindowRect(window, &mut rect) }.ok()?;
    Some(rect)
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

/// 窗口的类名；窗口不存在时是空串。
fn class_name(window: HWND) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: 缓冲区在调用期间有效，长度由切片给出。
    let len = unsafe { GetClassNameW(window, &mut buffer) };
    from_wide(&buffer, len.max(0) as usize)
}

/// 全部顶层窗口的句柄。只要句柄，不像 discovery 那样把标题、进程都读一遍。
fn all_windows() -> Vec<HWND> {
    /// EnumWindows 的回调：把句柄放进 lparam 指向的数组。
    unsafe extern "system" fn collect(window: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam 是 all_windows 传来的 &mut Vec<HWND>，EnumWindows 返回前一直有效。
        let windows = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
        windows.push(window);
        true.into()
    }
    let mut windows: Vec<HWND> = Vec::new();
    // SAFETY: lparam 指向 windows，回调只在 EnumWindows 返回前同步调用。
    let _ = unsafe { EnumWindows(Some(collect), LPARAM((&raw mut windows) as isize)) };
    windows
}
