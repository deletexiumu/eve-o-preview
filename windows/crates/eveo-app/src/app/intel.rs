// SPDX-License-Identifier: GPL-3.0-or-later
//
// 预警与翻译浮窗、聊天日志的接线，对应 macOS 的 AppCoordinator+ChatOverlays 与 ChatFeatureController 里碰平台的部分
// （docs/macos/design-intel-translate.md 9.2、9.3 节）。决定都在 eveo-app-core 里做（总控 ChatFeatures、
// 协调器的浮窗规划），这里只执行：
// - 跟踪服务：总控要求开始、重建或停止时建或丢掉 ChatLogTailer；50 毫秒的定时器取走它的消息交给总控。
// - 星图数据：总控第一次要求时开一个后台线程读（嵌进 exe 的数据与用户的覆盖文件），读完经通道交回。
// - 浮窗：协调器的 ApplyOverlays 交给 InfoOverlays；内容变了（新消息、换角色、按时间刷新）直接把新内容
//   交给可见的浮窗，不触发协调器重算。拖动结束与改配置的菜单项交给协调器。
// - 拖动上下文：浮窗的输入处理在窗口过程里，那时应用可能正被借用，不能去问协调器；
//   所以每次规划后把各浮窗的上下文算好放进共享的表，按下鼠标时直接取。
//
// 时钟：日志时间、「多久以前」与人名核对的节流用墙上时钟（1970 年以来的秒数）；协调器用单调时钟，两者不混用。
// 隐私：消息正文、说话人、人名与链接都不写进任何日志。

//! 预警浮窗与聊天日志。

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::{SystemTime, UNIX_EPOCH};

use eveo_app_core::chat::features::{ChatFeatures, StaticDataLoad, TailerCommand};
use eveo_app_core::chat::intel::IntelController;
use eveo_app_core::chat::static_file;
use eveo_app_core::chat_log::discovery::discover_channels;
use eveo_app_core::chat_log::{ChatLogMessage, ChatLogTailer};
use eveo_app_core::log::Logger;
use eveo_app_core::paths::DataPaths;
use eveo_app_core::pilots::PilotLookupService;
use eveo_app_core::pilots::store::PilotNameStore;
use eveo_app_core::state_store::StateStore;
use eveo_app_core::{DragContext, Event, OverlayMenuAction};
use eveo_core::chat_log::{ChatLogStatus, DiscoveredChannel};
use eveo_core::geometry::{ScreenPoint, ScreenRect};
use eveo_core::model::AppLanguage;
use eveo_core::overlay::OverlayKind;
use eveo_core::overlay::planner::OverlayPresentation;
use eveo_core::translation::switcher;
use eveo_platform_win::{esi, menu, shell};
use windows::Win32::Foundation::HWND;

use super::alerts::automatic_directory;
use super::intel_page::IntelPage;
use super::logging::{self, QuitTimer};
use super::translation::{self, TranslationPage};
use super::{App, Runtime};
use crate::menus::{self, ChannelMenuChoice, OverlayChoice};
use crate::overlays::{DragContextProvider, InfoOverlays, OverlayEvent};

/// 嵌进 exe 的星图数据（shared/static/eve-static.json，约 755 KB）。
const EMBEDDED_STATIC_DATA: &str = include_str!("../../../../../shared/static/eve-static.json");

/// 翻译的日志。
const TRANSLATION_LOG: Logger = Logger::new("Translation");
/// 预警与聊天日志的日志。
const CHAT_LOG: Logger = Logger::new("Chat");

/// 墙上时钟的秒数（1970 年以来）。系统时间早于 1970 年时记 0，只会让「多久以前」显示得不对，不会出错。
pub(super) fn wall_clock() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// 预警浮窗与聊天日志的运行状态。
pub(super) struct ChatRuntime {
    /// 总控（含预警与翻译功能）。
    pub(super) features: ChatFeatures,
    /// 「翻译」页只给显示用的状态（Key 的失败说明、测试结果）。
    pub(super) translation_page: TranslationPage,
    /// 「预警」页只给显示用的状态（星系查不到的角色）。
    pub(super) intel_page: IntelPage,
    /// state.json：手动设置的位置存在这里，重启后恢复。
    pub(super) state: StateStore,
    /// 聊天日志的跟踪服务；功能都关着时为 None。
    tailer: Option<ChatLogTailer>,
    /// 读星图数据的后台线程交回结果的通道；没在读时为 None。
    static_data: Option<Receiver<StaticDataLoad>>,
    /// 用户覆盖的星图数据文件（数据目录下的 eve-static.json）。
    static_override: PathBuf,
    /// 浮窗（回复翻译的接线也要摆放翻译浮窗的编辑窗口）。
    pub(super) overlays: InfoOverlays,
    /// 回复翻译的编辑窗口正在显示（上一次报给协调器的 ReplyComposing）。
    pub(super) reply_composing: bool,
    /// 各浮窗的拖动上下文，规划后算好；按下鼠标时浮窗的输入处理从这里取。
    drag_contexts: Rc<RefCell<BTreeMap<OverlayKind, DragContext>>>,
    /// 下一次按时间刷新浮窗的时刻（墙上时钟）；不用时为 None。
    refresh_at: Option<f64>,
    /// 日志目录里最近出现过的频道，「从日志添加」用；还没扫描过时为 None。
    pub(super) discovered: Option<Vec<DiscoveredChannel>>,
    /// 扫描线程交回结果的通道；没在扫描时为 None。
    pub(super) discovery: Option<Receiver<Vec<DiscoveredChannel>>>,
    /// 翻译浮窗频道切换按钮触发的后台扫描：记下浮窗种类、弹出锚点与结果通道，免得在主线程同步扫盘。
    pending_channel_menu: Option<(OverlayKind, ScreenPoint, Receiver<Vec<DiscoveredChannel>>)>,
}

impl ChatRuntime {
    /// 建运行状态：人名核对用 ESI，缓存放在 cache 目录；浮窗按需建，跟踪服务等配置交来再开。
    /// clipboard_owner 是回复翻译放进剪贴板时的所有者窗口（托盘的主消息窗口）。
    pub(super) fn new(paths: &DataPaths, language: AppLanguage, clipboard_owner: HWND) -> Self {
        let version = env!("CARGO_PKG_VERSION");
        let resolver = Box::new(move |names: &[String]| esi::resolve(names, version).result);
        let pilots = PilotLookupService::new(PilotNameStore::in_dir(&paths.cache_dir()), resolver);
        // 手动位置从 state.json 恢复；文件不存在或内容不对时从空表开始。
        let state = StateStore::load(paths.state_file());
        let intel = IntelController::new(state.state().manual_locations.clone(), Some(pilots));
        let drag_contexts: Rc<RefCell<BTreeMap<OverlayKind, DragContext>>> = Rc::default();
        let table = drag_contexts.clone();
        // 按下时把起点换成浮窗当前的 frame（拖动中被规划改过之前的位置以浮窗为准）；边缘判断用同一个 frame。
        let provider: DragContextProvider = Rc::new(move |kind: OverlayKind, frame: ScreenRect| {
            let mut context = table.borrow().get(&kind).cloned()?;
            context.start_frame = frame;
            context.edge_frame = frame;
            Some(context)
        });
        Self {
            features: ChatFeatures::new(intel, language)
                .with_translation(translation::controller(paths, clipboard_owner)),
            translation_page: TranslationPage::default(),
            intel_page: IntelPage::default(),
            state,
            tailer: None,
            static_data: None,
            static_override: paths.config_file().with_file_name(static_file::FILE_NAME),
            overlays: InfoOverlays::new(language, provider),
            reply_composing: false,
            drag_contexts,
            refresh_at: None,
            discovered: None,
            discovery: None,
            pending_channel_menu: None,
        }
    }
}

impl App {
    /// 配置变了（含启动时的第一次）：交给总控，按它的要求开始、重建或停止跟踪，必要时开始读星图数据，
    /// 然后刷新可见的浮窗（频道、开关与「保留最近」都可能影响内容）。
    pub(super) fn chat_config_changed(&mut self) {
        let now = wall_clock();
        let config = self.coordinator.config().clone();
        match self.chat.features.apply(&config, now) {
            Some(TailerCommand::Start(request)) => {
                // 先丢掉旧服务（停掉它的线程），新服务从头定起点并补读。
                self.chat.tailer = None;
                // 线程建不出来（系统资源耗尽）时按停止处理，下次配置变化再试。
                self.chat.tailer = ChatLogTailer::start(request, &automatic_directory()).ok();
            }
            Some(TailerCommand::Stop) => {
                self.chat.tailer = None;
                self.chat_status_changed(ChatLogStatus::Stopped, now);
            }
            None => {}
        }
        if self.chat.features.take_static_data_request() {
            self.load_static_data();
        }
        self.show_chat_status();
        self.refresh_overlays(None);
    }

    /// 聊天日志的跟踪状态，填设置窗口的预警页时用。
    pub(super) fn chat_log_status(&self) -> &ChatLogStatus {
        self.chat.features.chat_log_status()
    }

    /// 设置窗口开着时刷新预警页的状态行（聊天日志的跟踪状态）。
    fn show_chat_status(&self) {
        if let Some(window) = &self.settings {
            eveo_ui::chat::show_intel_status(window, self.chat.features.chat_log_status());
        }
    }

    /// 界面语言变了：浮窗的固定文字与各行的用语都换成新语言。
    pub(super) fn chat_language_changed(&mut self) {
        self.chat.overlays.set_language(self.language);
        self.chat.features.set_language(self.language, wall_clock());
        self.show_chat_status();
        self.refresh_overlays(None);
    }

    /// 协调器的浮窗规划：建、移、显示或隐藏浮窗，换活动角色；这一次才变成可见的浮窗补一次内容
    /// （不可见时内容更新被跳过了），换了活动角色时全部可见的浮窗都换内容。
    pub(super) fn apply_overlays(&mut self, presentations: &[OverlayPresentation], active: Option<String>) {
        // 先记下之前可见的浮窗：新变成可见的要补一次内容。
        let before = self.chat.features.visible().clone();
        self.chat.overlays.apply(presentations, &self.screens);
        let after: BTreeSet<OverlayKind> = presentations
            .iter()
            .filter(|p| p.is_visible)
            .map(|p| p.kind)
            .collect();
        self.chat.features.set_visible(after.clone());
        let character_changed = self.chat.features.set_active_character(active, wall_clock());
        let stale: BTreeSet<OverlayKind> = after
            .into_iter()
            .filter(|kind| character_changed || !before.contains(kind))
            .collect();
        self.refresh_overlays(Some(&stale));
        self.update_overlay_drag_contexts();
    }

    /// 重算各浮窗的拖动上下文（吸附目标随缩略图与另一个浮窗的位置变化）。在每次缩略图或浮窗的规划之后调用。
    pub(super) fn update_overlay_drag_contexts(&self) {
        let contexts = self
            .coordinator
            .overlay_presentations()
            .iter()
            .filter_map(|p| Some((p.kind, self.coordinator.overlay_drag_context(p.kind)?)))
            .collect();
        *self.chat.drag_contexts.borrow_mut() = contexts;
    }

    /// 定时器里调用：取走跟踪服务的消息、星图数据与人名核对的结果、浮窗的事件，并按时间刷新。
    pub(super) fn chat_tick(&mut self, runtime: &Rc<Runtime>) {
        let now = wall_clock();
        let mut stale = BTreeSet::new();
        let mut all = false;
        // 先取走全部消息再处理：处理中要可变借用总控，不能同时借着跟踪服务。
        let messages = self
            .chat
            .tailer
            .as_ref()
            .map(ChatLogTailer::drain)
            .unwrap_or_default();
        for message in messages {
            match message {
                ChatLogMessage::Events(events) => stale.extend(self.chat.features.events(events, now)),
                // 状态变了：浮窗的状态行要换。
                ChatLogMessage::Status(status) => {
                    if self.chat_status_changed(status, now) {
                        all = true;
                        // 预警页的状态行也跟着换。
                        self.show_chat_status();
                    }
                }
                // 跟踪的日志文件变了：翻译浮窗的状态行可能要提示（或不再提示）「EVE 没写这些频道的日志」。
                ChatLogMessage::Followed(followed) => {
                    if self.chat.features.followed_changed(followed, now) {
                        stale.insert(OverlayKind::Translation);
                    }
                }
            }
        }
        if let Some(receiver) = &self.chat.static_data
            && let Ok(result) = receiver.try_recv()
        {
            self.chat.static_data = None;
            self.chat.features.static_data_loaded(result, now);
            CHAT_LOG.info(format_args!(
                "星图数据：{}",
                self.chat.features.static_data_state()
            ));
            all = true;
        }
        // 「从日志添加」的扫描结果。
        self.take_discovered();
        stale.extend(self.chat.features.tick(now));
        // 翻译：测试结果换成页面上的文字；控制器记下的日志行（只有条数、状态码与耗时，不含原文与 Key）写进诊断日志。
        self.take_translation_test();
        if let Some(translation) = self.chat.features.translation_mut() {
            for line in translation.take_log_lines() {
                TRANSLATION_LOG.info(line);
            }
        }
        self.show_translation_page();
        // 预警：新的线索可能覆盖了手动位置，写回 state.json；页上的位置与「多久以前」随之刷新。
        self.save_manual_locations();
        self.show_intel_page();
        // 「多久以前」与过期清理：到点时刷新全部可见的浮窗，refresh_overlays 会重新安排下一次。
        if self.chat.refresh_at.is_some_and(|at| now >= at) {
            all = true;
        }
        if all {
            self.refresh_overlays(None);
        } else if !stale.is_empty() {
            self.refresh_overlays(Some(&stale));
        }
        // 浮窗的事件最后处理：菜单是模态的，弹出期间消息循环照常转，放在最后不会耽误上面的刷新。
        for event in self.chat.overlays.drain_events() {
            self.overlay_event(event, runtime);
        }
        // 频道切换按钮的后台扫描完成后，在此弹出模态菜单并处理用户选择。
        self.poll_channel_menu(runtime);
        // 回复翻译的请求可能刚有了结果（成功后清空草稿、returnToGame 收起编辑窗口）：编辑窗口跟上控制器。
        self.sync_reply_editor(runtime);
    }

    /// 应用退出：停掉人名核对（有改动时同步存盘）与翻译，再停聊天日志的跟踪服务。分两步，各记耗时。
    pub(super) fn chat_stop(&mut self, quit: &mut QuitTimer) {
        quit.step("停止人名核对与翻译", || {
            self.chat.features.stop(wall_clock())
        });
        quit.step("停止聊天日志", || self.chat.tailer = None);
    }

    /// 交给总控一个新的跟踪状态；真的变了时记一行日志并返回真。
    fn chat_status_changed(&mut self, status: ChatLogStatus, now: f64) -> bool {
        let old = self.chat.features.chat_log_status().clone();
        let changed = self.chat.features.status_changed(status, now);
        if changed {
            logging::chat_status_changed(&old, self.chat.features.chat_log_status());
        }
        changed
    }

    /// 设置页的按钮改了某个浮窗的内容（Key、重试、清空缓存、手动位置）：刷新那个浮窗。
    pub(super) fn refresh_overlay(&mut self, kind: OverlayKind) {
        self.refresh_overlays(Some(&BTreeSet::from([kind])));
    }

    /// 把新内容交给可见的浮窗：kinds 为 None 时是全部可见的浮窗，否则只刷新其中可见的那些。
    /// 刷新后重新安排按时间的刷新。
    fn refresh_overlays(&mut self, kinds: Option<&BTreeSet<OverlayKind>>) {
        let now = wall_clock();
        let visible = self.chat.features.visible().clone();
        for kind in visible.iter().filter(|k| kinds.is_none_or(|set| set.contains(k))) {
            let content = self.chat.features.content(*kind, now);
            self.chat.overlays.set_content(*kind, &content);
        }
        self.chat.refresh_at = self.chat.features.next_refresh(now);
    }

    /// 开一个后台线程读星图数据；读完经通道交回，由定时器取走。线程建不出来时按缺失处理。
    fn load_static_data(&mut self) {
        // 环境变量在主线程上读（读一次即可），后台线程只管读文件与解码。
        let (sender, receiver) = mpsc::channel();
        let environment = std::env::var_os(static_file::ENVIRONMENT_VARIABLE)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let user_override = self.chat.static_override.clone();
        let spawned = std::thread::Builder::new()
            .name("static-data".to_owned())
            .spawn(move || {
                let result = static_file::load(environment.as_deref(), &user_override, EMBEDDED_STATIC_DATA);
                // 应用已退出、通道已丢时发送失败，结果也就不需要了。
                let _ = sender.send(result);
            });
        match spawned {
            Ok(_) => self.chat.static_data = Some(receiver),
            Err(_) => {
                self.chat
                    .features
                    .static_data_loaded(StaticDataLoad::Missing, wall_clock());
            }
        }
    }

    /// 处理浮窗报来的一个事件。
    fn overlay_event(&mut self, event: OverlayEvent, runtime: &Rc<Runtime>) {
        match event {
            OverlayEvent::DragEnded(kind, frame) => {
                self.send(Event::OverlayDragEnded { kind, frame }, runtime)
            }
            OverlayEvent::Menu { kind, point, row } => self.overlay_menu(kind, point, row, runtime),
            OverlayEvent::ChannelSwitcher { kind, point } => {
                self.overlay_channel_menu(kind, point);
            }
            OverlayEvent::Reply { click, point, .. } => self.reply_click(click, point, runtime),
            // 拖动开始与取消只影响浮窗自己（它不让规划改正在拖动的浮窗），协调器不需要知道。
            OverlayEvent::DragBegan(_) | OverlayEvent::DragCancelled(_) => {}
        }
    }

    /// 在光标处弹出浮窗的右键菜单并执行选中的一项。
    fn overlay_menu(
        &mut self,
        kind: OverlayKind,
        point: ScreenPoint,
        row: Option<usize>,
        runtime: &Rc<Runtime>,
    ) {
        // 光标下那一行在弹菜单前取一份：菜单弹出期间新消息可能到来，行号会指向别的消息。
        let line = row.and_then(|row| self.chat.overlays.line(kind, row));
        let locked = self.coordinator.profile().behavior.lock_layout;
        // 翻译浮窗多两项（回复翻译设计 7.4 节）：「回复这一条…」与「显示输入条」。
        let show_reply_bar =
            (kind == OverlayKind::Translation).then(|| self.coordinator.profile().translation.reply.show_bar);
        let entries = menus::overlay_menu(locked, line.as_ref(), show_reply_bar, self.language);
        // 编辑窗口开着时菜单以它为主人，弹菜单不会让它失去焦点而收起。
        let chosen = menu::popup(self.reply_menu_owner(kind), point, &entries);
        // 模态菜单关闭后光标可能已移出浮窗，主动清除悬停态，避免按钮或行高亮卡住。
        self.chat.overlays.clear_hover(kind);
        let Some(choice) = chosen
            .ok()
            .flatten()
            .and_then(|id| menus::overlay_choice(id, line.as_ref()))
        else {
            return;
        };
        match choice {
            OverlayChoice::ScrollToLatest => self.chat.overlays.scroll_to_latest(kind),
            // 剪贴板被别的程序占着时放不进去；没有可提示的地方，用户再点一次即可。
            OverlayChoice::Copy(text) => {
                let _ = shell::copy_text(self.tray.hwnd(), &text);
            }
            OverlayChoice::Open(url) => {
                shell::open_url(&url);
            }
            OverlayChoice::Clear => {
                if self.chat.features.clear(kind) {
                    self.refresh_overlays(Some(&BTreeSet::from([kind])));
                }
            }
            OverlayChoice::Coordinator(action) => self.send(Event::OverlayMenu { kind, action }, runtime),
            OverlayChoice::ReplyToLine(id) => self.reply_to_line(id, runtime),
            OverlayChoice::ToggleReplyBar => self.toggle_reply_bar(runtime),
        }
    }

    /// 点击了翻译浮窗的频道切换按钮：在后台线程扫最近 24 小时的日志频道，结果在定时器里取回后弹菜单。
    /// 重复点击时替换旧的待弹请求，旧线程的发送端被丢弃后自然结束。
    fn overlay_channel_menu(&mut self, kind: OverlayKind, point: ScreenPoint) {
        if kind != OverlayKind::Translation {
            return;
        }
        let configured = self.coordinator.config().general.eve_log_directory.clone();
        let automatic = automatic_directory();
        let (sender, receiver) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("chat-channel-menu".to_owned())
            .spawn(move || {
                // 扫描期间用户再次点击或退出应用时接收端已丢掉，发送失败无妨。
                let _ = sender.send(discover_channels(configured.as_deref(), &automatic, wall_clock()));
            });
        if spawned.is_ok() {
            self.chat.pending_channel_menu = Some((kind, point, receiver));
        }
    }

    /// 定时器里检查频道切换的后台扫描：完成后同步刷新设置页列表，并在浮窗仍可见时弹出单选切换菜单。
    fn poll_channel_menu(&mut self, runtime: &Rc<Runtime>) {
        let Some((_, _, receiver)) = &self.chat.pending_channel_menu else {
            return;
        };
        let discovered = match receiver.try_recv() {
            Ok(found) => found,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.chat.pending_channel_menu = None;
                return;
            }
        };
        let Some((kind, point, _)) = self.chat.pending_channel_menu.take() else {
            return;
        };
        // 同步更新设置页里的「从日志添加」列表，保证下拉框下标与最新发现结果一致。
        self.chat.discovered = Some(discovered.clone());
        self.show_discovered();
        // 扫描期间浮窗可能被隐藏或关闭，此时不再弹菜单。
        if !self.chat.features.visible().contains(&kind) {
            return;
        }
        let selected = self.coordinator.profile().translation.channels.clone();
        let active = self.chat.features.active_character();
        let (entries, choices) =
            menus::translation_channel_menu(&selected, &discovered, active, self.language);
        let chosen = menu::popup(self.tray.hwnd(), point, &entries);
        // 菜单关闭后清除按钮的悬停高亮，避免光标在菜单外松开后按钮一直亮着。
        self.chat.overlays.clear_hover(kind);
        let Some(choice) = chosen
            .ok()
            .flatten()
            .and_then(|id| menus::translation_channel_choice(id, &choices))
        else {
            return;
        };
        match choice {
            ChannelMenuChoice::Select(channel) => {
                // 已经是唯一且带相同 ID 的翻译频道时不做无谓的重建，免得清空列表重读。
                if switcher::is_only_selected(&channel, &self.coordinator.profile().translation.channels) {
                    return;
                }
                let mut config = self.coordinator.config().clone();
                if let Some(profile) = config.active_profile_mut() {
                    profile.translation.channels = vec![channel];
                }
                self.send(Event::ConfigEdited(config), runtime);
            }
            ChannelMenuChoice::OpenSettings => self.send(
                Event::OverlayMenu {
                    kind,
                    action: OverlayMenuAction::OpenSettings,
                },
                runtime,
            ),
        }
    }
}
