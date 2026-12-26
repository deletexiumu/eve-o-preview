// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「同步缩放」（thumbnail.syncResize），对应 macOS 的 AppCoordinator+SyncResize.swift：
// 拖动边缘缩放一个角色缩略图时，其他缩略图实时变成同样大小，位置不变；松手时一起写进配置。
//
// 拖动中不改配置也不重新规划：用改过尺寸的配置方案副本算出其他缩略图松手后的 frame，直接移动窗口。
// 跟着动的窗口记进 session.interacting_windows，拖动中的重算（每秒的轮询等）就不会把它们改回去；
// 拖动以任何方式结束后，下一次重算把它们从那里去掉，再按配置摆放。

//! 同步缩放。

use std::collections::HashSet;

use eveo_core::geometry::{ScreenRect, size_scale_at};
use eveo_core::layout::size_sync;
use eveo_core::model::{Profile, ThumbnailLayout, WindowId};
use eveo_core::planning::planner;

use super::Coordinator;
use crate::event::Effect;

/// 尺寸相差不到这么多时视为相同：判断一次拖动有没有改尺寸，以及改后的尺寸是不是默认尺寸。
const SIZE_TOLERANCE: f64 = 0.5;

/// 进行中的同步缩放。只在拖动确实改过尺寸后才有；同一时间只有一个鼠标，所以最多一个。
/// `followers` 单独记，是为了放开时不碰因别的原因处在交互中的窗口。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SyncResize {
    /// 用户正在拖的缩略图。
    source: WindowId,
    /// 跟着改了大小的其他缩略图。
    followers: HashSet<WindowId>,
}

impl Coordinator {
    /// 拖动中：`frame` 是正在拖的缩略图当前的位置。打开了同步缩放且改了尺寸时，让其他可见的缩略图跟上。
    ///
    /// 只移动没缩放时什么也不做。先放大又拖回原来大小时，已经跟着动过的窗口要一起回到原来大小，
    /// 所以有 `sync_resize` 时尺寸没变也要算一次。
    pub(super) fn drag_moved(&mut self, id: WindowId, frame: ScreenRect) {
        // 开关关着是最常见的情况，每次鼠标移动都会走到这里，先挡掉。
        // 拖动已被取消（缩略图刚被隐藏）时迟到的事件也不处理，否则跟随的窗口没有人放开。
        if !self.profile().thumbnail.sync_resize || !self.session.interacting_windows.contains(&id) {
            return;
        }
        let Some(name) = self.character_of(id) else {
            return;
        };
        let resized = self.is_resized(id, frame);
        if !resized && self.sync_resize.is_none() {
            return;
        }
        // 只在副本上改：拖动中写配置会触发写盘、热键重建与设置窗口刷新。
        let mut preview = self.profile().clone();
        if resized {
            let layout = self.resized_layout(frame);
            // 尺寸没变时副本保持原样，算出的就是原来的位置与大小。
            store_layout(&mut preview, name, layout, true);
        }
        // 与松手后的规划用同一套规则，松手时其他缩略图不会再跳一下。
        let frames = planner::base_frames(self.registry.clients(), &preview, &self.screens);
        // 隐藏的缩略图不用动：松手后的规划会带上新尺寸。
        let moves: Vec<(WindowId, ScreenRect)> = self
            .last_plan
            .presentations
            .iter()
            .filter(|p| p.is_visible && p.id != id)
            .filter_map(|p| frames.get(&p.id).map(|frame| (p.id, *frame)))
            .collect();
        let followers: HashSet<WindowId> = moves.iter().map(|(id, _)| *id).collect();
        self.session.interacting_windows.extend(&followers);
        self.sync_resize = Some(SyncResize {
            source: id,
            followers,
        });
        self.effects.push(Effect::MoveThumbnails(moves));
    }

    /// 每次重算时调用：用户拖的那个缩略图已不在拖动（松手、取消、被隐藏或客户端退出）时，
    /// 放开跟着动的窗口，这次重算就会按配置摆放它们。
    pub(super) fn release_followers(&mut self) {
        let finished = self
            .sync_resize
            .as_ref()
            .is_some_and(|sync| !self.session.interacting_windows.contains(&sync.source));
        // 先取走状态再放开，下一次同步缩放从头开始记。
        if finished && let Some(sync) = self.sync_resize.take() {
            self.session
                .interacting_windows
                .retain(|id| !sync.followers.contains(id));
        }
    }

    /// 这个窗口的角色名；登录与未知客户端、已消失的窗口为 `None`。
    fn character_of(&self, id: WindowId) -> Option<String> {
        let client = self.registry.client_with_id(id)?;
        client.character_name().map(str::to_owned)
    }

    /// `frame` 与拖动前的基准 frame 相比有没有改尺寸。没有规划过（不应发生）时当作没改，不影响其他角色。
    pub(super) fn is_resized(&self, id: WindowId, frame: ScreenRect) -> bool {
        self.base_frame(id).is_some_and(|start| {
            (start.width - frame.width).abs() >= SIZE_TOLERANCE
                || (start.height - frame.height).abs() >= SIZE_TOLERANCE
        })
    }

    /// 缩放后要保存的记录：`frame` 的位置，加上按所在屏幕换回的逻辑尺寸。
    ///
    /// 存两位小数：150% 屏上的 577 像素是 384.666…，配置文件里写 384.67。
    /// 尺寸是默认值时宽高存 `None`，以后改默认尺寸时这个缩略图跟着变。
    pub(super) fn resized_layout(&self, frame: ScreenRect) -> ThumbnailLayout {
        let factor = size_scale_at(&self.screens, frame.center());
        let logical = |v: f64| (v / factor * 100.0).round() / 100.0;
        let (width, height) = (logical(frame.width), logical(frame.height));
        let default = self.profile().thumbnail.default_size;
        let is_default = (width - default.width).abs() < SIZE_TOLERANCE
            && (height - default.height).abs() < SIZE_TOLERANCE;
        let (width, height) = (!is_default).then_some((width, height)).unzip();
        ThumbnailLayout {
            x: frame.x,
            y: frame.y,
            width,
            height,
        }
    }
}

/// 拖动中的预览与松手后的保存都走这里，两者的结果才会一致。
/// 写入一个角色的记录；`sync` 为真时其他角色（包括不在线的）的宽高也改成一样。
pub(super) fn store_layout(profile: &mut Profile, name: String, layout: ThumbnailLayout, sync: bool) {
    if sync {
        size_sync::set_all_sizes(profile, layout.width, layout.height);
    }
    profile.layouts.insert(name, layout);
}
