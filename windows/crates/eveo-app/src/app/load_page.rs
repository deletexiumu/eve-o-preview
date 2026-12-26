// SPDX-License-Identifier: GPL-3.0-or-later
//
// 设置窗口「帧率与负载」页与应用之间的连接（docs/design-fps-limit.md 第 5、6 节）：
// - 限帧的开关与帧数在配置的 general.frameCap，改了就读回，写驱动由 frame_cap 模块推迟进行；
// - 采样与限制前后对比在 eveo_app_core::load_monitor，页面可见时每秒采样一次，这里由定时器推进；
// - 对比要求的状态与配置不同时立即改驱动（desired_frame_cap 会考虑对比），对比结束、取消或离开页面时改回配置的值。
//   在对比途中退出应用时，等驱动改回去再退出；异常结束时由下次启动的同步改回去。

//! 「帧率与负载」页。

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use eveo_app_core::Event;
use eveo_app_core::load_monitor::{LoadContext, LoadMonitor};
use eveo_core::frame_cap::FrameCapStatus;
use eveo_core::load::AbortReason;
use eveo_platform_win::load::LoadSampler;
use eveo_ui::load;
use slint::ComponentHandle;

use super::{App, Input, Runtime, post};

/// 这一页的编号，与 settings.slint 一致。
const PAGE: i32 = 10;
/// 退出时最多等驱动多久。
const QUIT_TIMEOUT: Duration = Duration::from_secs(3);

/// 「帧率与负载」页发给应用的输入。
#[derive(Debug, Clone, Copy)]
pub(super) enum LoadInput {
    /// 改了限帧的开关或帧数。
    Edited,
    /// 开始对比。
    Compare,
    /// 取消对比。
    Cancel,
}

/// 建监视器。采样器在后台线程里建，页面可见时才有。
pub(super) fn monitor() -> LoadMonitor {
    LoadMonitor::new(Arc::new(|| {
        let mut sampler = LoadSampler::new();
        Box::new(move |pids| sampler.sample(pids))
    }))
}

/// 接上页的回调：转成输入排队，不在 Slint 的事件处理中途借用应用。
pub(super) fn connect(window: &eveo_ui::SettingsWindow, runtime: &Rc<Runtime>) {
    let model = window.global::<eveo_ui::LoadModel>();
    let weak = Rc::downgrade(runtime);
    model.on_edited(move || post(&weak, Input::Load(LoadInput::Edited)));
    let weak = Rc::downgrade(runtime);
    model.on_compare(move || post(&weak, Input::Load(LoadInput::Compare)));
    let weak = Rc::downgrade(runtime);
    model.on_cancel(move || post(&weak, Input::Load(LoadInput::Cancel)));
}

impl App {
    /// 处理页的输入。
    pub(super) fn load_input(&mut self, input: LoadInput, runtime: &Rc<Runtime>) {
        match input {
            LoadInput::Edited => {
                let Some(window) = &self.settings else {
                    return;
                };
                // 与「通用」页一样：从协调器手里的配置出发，只换这一页的值，有变化才交回去。
                let mut config = self.coordinator.config().clone();
                load::read_frame_cap(window, &mut config.general);
                if &config != self.coordinator.config() {
                    self.send(Event::ConfigEdited(config), runtime);
                }
            }
            LoadInput::Compare => {
                let before = self.load.limit_override();
                self.load.start(&self.load_context(), self.now());
                self.load_changed(before);
            }
            LoadInput::Cancel => {
                let before = self.load.limit_override();
                self.load.cancel();
                self.load_changed(before);
            }
        }
    }

    /// 定时器里调用：核对页面是否可见，推进采样与对比。
    pub(super) fn load_tick(&mut self) {
        // 最小化时也算不可见；只是被游戏窗口盖住时照常采样，对比期间用户可以点回游戏。
        let visible = self.settings.as_ref().is_some_and(|window| {
            let state = window.window();
            state.is_visible() && !state.is_minimized() && window.get_page() == PAGE
        });
        let before = self.load.limit_override();
        let now = self.now();
        self.load.set_visible(visible, now);
        let context = self.load_context();
        let sampled = self.load.tick(&context, now);
        // 驱动写不进去（要管理员权限、驱动报错）时不必等到超时。
        if self.load.limit_override().is_some() && self.frame_cap.has_failed(self.desired_frame_cap()) {
            self.load.stop(AbortReason::NotApplied);
        }
        if sampled || self.load.limit_override() != before {
            self.load_changed(before);
        }
    }

    /// 样本或对比变了：对比要求的状态与 `before` 不同时立即改驱动，再刷新页面。
    fn load_changed(&mut self, before: Option<bool>) {
        if self.load.limit_override() != before {
            let desired = self.desired_frame_cap();
            self.frame_cap.sync(desired);
        }
        if let Some(window) = &self.settings {
            self.show_load(window);
        }
    }

    /// 监视器要的现状。
    fn load_context(&self) -> LoadContext {
        LoadContext {
            clients: self
                .coordinator
                .registry()
                .clients()
                .iter()
                .map(|c| c.pid)
                .collect(),
            // 前台是本工具时取最近用过的客户端，点「开始对比」不算切换。
            active: self.coordinator.active_pid(),
            limited: matches!(self.frame_cap.status(), FrameCapStatus::Applied(_)),
            applied: self.frame_cap.is_applied(self.desired_frame_cap()),
        }
    }

    /// 填整页：限帧的设置与状态、负载与对比。在打开窗口、配置变化与换语言时调用。
    pub(super) fn show_load_page(&self, window: &eveo_ui::SettingsWindow) {
        load::show_frame_cap(window, &self.coordinator.config().general);
        self.show_frame_cap(window);
        self.show_load(window);
    }

    /// 填负载与对比两组。
    fn show_load(&self, window: &eveo_ui::SettingsWindow) {
        let clients = self.coordinator.registry().clients();
        load::show_live(
            window,
            clients,
            self.load.samples(),
            self.load.history().points(),
            self.language,
        );
        let state = load::CompareState {
            progress: self.load.progress(self.now()),
            abort: self.load.abort_reason(),
            outcome: self.load.outcome(),
        };
        load::show_comparison(window, &state, clients, self.language);
    }

    /// 退出时调用：驱动里还是对比用的值、或刚改的设置还没写进去时，写成配置的值再退出。
    pub(super) fn load_quit(&mut self) {
        self.load.cancel();
        let desired = self.desired_frame_cap();
        self.frame_cap.finish(desired, QUIT_TIMEOUT);
    }
}
