// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「总览」页与应用之间的连接（docs/design-overview-pack.md 第 5、6 节）。核对与写入在
// eveo_app_core::overview 的后台线程里，这里决定什么时候核对：
// - 应用启动时；
// - 开关或日志目录变了时（总览文件夹的位置由日志目录推出）；
// - 每次进到「总览」页时（用户可能刚改名或删掉了自己的同名文件）。

//! 自带总览。

use std::path::Path;
use std::rc::Rc;

use eveo_app_core::overview::{OverviewRequest, OverviewService};
use eveo_app_core::{Event, ForegroundOwner};
use eveo_core::overview::{eve_directory, manifest, overview_directory};
use eveo_platform_win::known_folders;
use eveo_ui::overview;
use slint::ComponentHandle;

use super::{App, Input, Runtime, post, shell};

/// 这一页的编号，与 settings.slint 一致。
const PAGE: i32 = 11;

/// 「总览」页发给应用的输入。
#[derive(Debug, Clone, Copy)]
pub(super) enum OverviewInput {
    /// 改了开关。
    Edited,
    /// 在资源管理器里打开总览文件夹。
    Reveal,
}

/// 自带总览的运行时状态。
#[derive(Default)]
pub(super) struct OverviewRuntime {
    /// 后台核对。
    service: OverviewService,
    /// 上次请求核对时的输入，配置变化时比较。
    requested: Option<OverviewRequest>,
    /// 上一次定时器时「总览」页是否看得见，用来发现「刚进到这一页」。
    visible: bool,
}

/// 接上页的回调：转成输入排队，不在 Slint 的事件处理中途借用应用。
pub(super) fn connect(window: &eveo_ui::SettingsWindow, runtime: &Rc<Runtime>) {
    let model = window.global::<eveo_ui::OverviewModel>();
    let weak = Rc::downgrade(runtime);
    model.on_edited(move || post(&weak, Input::Overview(OverviewInput::Edited)));
    let weak = Rc::downgrade(runtime);
    model.on_reveal(move || post(&weak, Input::Overview(OverviewInput::Reveal)));
}

/// 「文档」文件夹。读不到时按默认位置拼；都没有时返回 `None`，不猜一个相对路径去写。
fn documents() -> Option<String> {
    known_folders::documents()
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| Path::new(&home).join("Documents")))
        .map(|path| path.display().to_string())
}

impl App {
    /// 处理页的输入。
    pub(super) fn overview_input(&mut self, input: OverviewInput, runtime: &Rc<Runtime>) {
        match input {
            OverviewInput::Edited => {
                let Some(window) = &self.settings else {
                    return;
                };
                // 从协调器手里的配置出发，只换这一项，有变化才交回去；核对由 ConfigChanged 触发。
                let mut config = self.coordinator.config().clone();
                config.general.install_overview = overview::read_install(window);
                if &config != self.coordinator.config() {
                    self.send(Event::ConfigEdited(config), runtime);
                }
            }
            // 文件夹还没建时 reveal 打开最近的存在的上一级。
            OverviewInput::Reveal => shell::reveal(Path::new(&self.overview_folder())),
        }
    }

    /// 总览文件夹，显示在页上。
    fn overview_folder(&self) -> String {
        let configured = self.coordinator.config().general.eve_log_directory.as_deref();
        overview_directory(configured, &documents().unwrap_or_else(|| "Documents".to_owned()))
    }

    /// 核对一次，需要时放入。启动时调用。
    pub(super) fn overview_check(&mut self) {
        let Some(documents) = documents() else {
            return;
        };
        let general = &self.coordinator.config().general;
        let request = OverviewRequest {
            eve_directory: eve_directory(general.eve_log_directory.as_deref(), &documents),
            enabled: general.install_overview,
        };
        self.overview.requested = Some(request.clone());
        self.overview.service.request(request);
    }

    /// 配置变化后：开关或日志目录变了才核对，别的设置不引起读盘。
    pub(super) fn overview_config_changed(&mut self) {
        let general = &self.coordinator.config().general;
        let same = self.overview.requested.as_ref().is_some_and(|last| {
            last.enabled == general.install_overview
                && documents().is_some_and(|documents| {
                    last.eve_directory == eve_directory(general.eve_log_directory.as_deref(), &documents)
                })
        });
        if !same {
            self.overview_check();
        }
        if let Some(window) = &self.settings {
            self.show_overview(window);
        }
    }

    /// 定时器里调用：刚进到「总览」页时核对一次；有新结果时刷新页面。
    pub(super) fn overview_tick(&mut self) {
        let visible = self.settings.as_ref().is_some_and(|window| {
            let state = window.window();
            state.is_visible()
                && !state.is_minimized()
                && window.get_page() == PAGE
                && self.foreground == Some(ForegroundOwner::SelfApp)
        });
        // 从别的窗口切回来也算刚进来（所以上面要求本工具在前台）：用户多半刚在资源管理器里动过文件。
        if visible && !self.overview.visible {
            self.overview_check();
        }
        self.overview.visible = visible;
        if self.overview.service.tick()
            && let Some(window) = &self.settings
        {
            self.show_overview(window);
        }
    }

    /// 填整页。在打开窗口、配置变化、换语言与有新结果时调用。
    pub(super) fn show_overview(&self, window: &eveo_ui::SettingsWindow) {
        overview::show_install(window, self.coordinator.config().general.install_overview);
        overview::show_manifest(window, manifest());
        let report = self.overview.service.report();
        overview::show_status(
            window,
            &self.overview_folder(),
            report.map(|report| (report.status, report.name.as_str())),
        );
    }
}
