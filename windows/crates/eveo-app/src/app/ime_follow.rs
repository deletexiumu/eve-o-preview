// SPDX-License-Identifier: GPL-3.0-or-later
//
// 输入法候选框跟随与应用之间的连接（docs/design-ime-follow.md 第 4 节）。
// 监听与发消息都在平台层自己的线程里；这里只按「通用」页的开关启停，并把线程报告的事件写进日志。

//! 输入法候选框跟随的启停。

use eveo_app_core::log::Logger;
use eveo_platform_win::ime_follow::{ImeFollow, ImeFollowEvent, ImeFollowOptions};

use super::App;

/// 候选框跟随的日志。
const LOG: Logger = Logger::new("ImeFollow");

impl App {
    /// 让跟随的运行状态与配置一致：启动时与配置变化后调用，状态已经相符时什么也不做。
    pub(super) fn ime_follow_config_changed(&mut self) {
        let wanted = self.coordinator.config().general.ime_follow;
        if wanted == self.ime_follow.is_some() {
            return;
        }
        if !wanted {
            // 丢弃时停掉线程、摘掉钩子。
            self.ime_follow = None;
            LOG.info("输入法候选框跟随已关闭");
            return;
        }
        match ImeFollow::start(ImeFollowOptions::default()) {
            Ok(follow) => {
                self.ime_follow = Some(follow);
                LOG.info("输入法候选框跟随已打开");
            }
            // 装不上钩子（极少见）：其他功能照常，下次配置变化时再试。
            Err(message) => LOG.error(format_args!("输入法候选框跟随启动失败：{message}")),
        }
    }

    /// 定时器里调用：把线程报告的事件写进日志。
    pub(super) fn ime_follow_tick(&mut self) {
        let Some(follow) = &self.ime_follow else {
            return;
        };
        for event in follow.drain() {
            match event {
                ImeFollowEvent::Positioned {
                    window,
                    delivered: true,
                } => {
                    LOG.info(format_args!("客户端 {:#x}：已把输入位置告诉系统", window.0));
                }
                // 常见原因：客户端以管理员运行而本工具不是，「环境检查」页会列出它。
                ImeFollowEvent::Positioned {
                    window,
                    delivered: false,
                } => {
                    LOG.error(format_args!(
                        "客户端 {:#x}：输入位置没有送达，稍后自动重发",
                        window.0
                    ));
                }
            }
        }
    }
}
