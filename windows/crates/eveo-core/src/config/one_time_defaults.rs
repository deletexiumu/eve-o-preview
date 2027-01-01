// SPDX-License-Identifier: GPL-3.0-or-later
//
// 给已有配置补上后来新增的默认值，每一项只补一次，对应 macOS 的 Config/OneTimeDefaults.swift。
// 新建的配置方案经 `Profile::make_new` 直接带上新默认值；已经存在的配置文件里对应的字段早已写成空值，
// 解码时分不清「从没设置过」与「用户清空了」，所以由应用在启动时按项补一次，补过的项记在状态文件里，
// 之后用户删掉也不会再补回来。项的 id 两端相同：从 macOS 导入的状态文件里已补过的项，这里不会重复补。

//! 一次性补上的默认值。

use crate::geometry::ScreenSize;
use crate::hotkeys::HotkeySpec;
use crate::model::{AppConfig, DEFAULT_TOGGLE_HIDE_ALL, Profile, ThumbnailSettings};

/// 「全部隐藏」的默认热键（`DEFAULT_TOGGLE_HIDE_ALL`），macOS v1.2 新增。
pub const TOGGLE_HIDE_ALL_HOTKEY: &str = "hotkeys.toggleHideAll.ctrlOptCmdH";

/// 「高亮活动客户端」默认打开（`OverlaySettings::highlight_enabled`），macOS v1.2.1 新增。
pub const HIGHLIGHT_ACTIVE_CLIENT: &str = "overlay.highlightEnabled.on";

/// 缩略图的缩放下限从 192×108 降到 96×54（`ThumbnailSettings::minimum_size`），1.16.0 新增。
/// 配置文件里总是写着下限，只改默认值对已有配置不起作用，所以要下调一次。
pub const SMALLER_MINIMUM_SIZE: &str = "thumbnail.minimumSize.96x54";

/// 1.16.0 之前的默认下限，只有下限仍是它的配置方案才下调。
const PREVIOUS_MINIMUM_SIZE: ScreenSize = ScreenSize::new(192.0, 108.0);

/// 全部的项，按加入的先后。以后新增的一次性默认值追加在末尾。
pub const ALL: [&str; 3] = [
    TOGGLE_HIDE_ALL_HOTKEY,
    HIGHLIGHT_ACTIVE_CLIENT,
    SMALLER_MINIMUM_SIZE,
];

/// Windows 版启动时要补的项。前两项在 Windows 版第一次发布时就已经是默认值，
/// 现有配置里与它们不同的值都是用户自己改的，不能再补。
const AT_STARTUP: [&str; 1] = [SMALLER_MINIMUM_SIZE];

/// Windows 版启动时还没补过的项。
pub fn pending_at_startup(applied: &[String]) -> Vec<&'static str> {
    pending(applied)
        .into_iter()
        .filter(|id| AT_STARTUP.contains(id))
        .collect()
}

/// 还没补过的项，保持 `ALL` 里的顺序。
pub fn pending(applied: &[String]) -> Vec<&'static str> {
    ALL.into_iter()
        .filter(|id| !applied.iter().any(|a| a == id))
        .collect()
}

/// 把 ids 里的各项补到配置的每个配置方案上；不认识的 id 忽略。配置原本就满足时原样返回。
pub fn apply<S: AsRef<str>>(ids: &[S], config: &AppConfig) -> AppConfig {
    let mut result = config.clone();
    for id in ids {
        for profile in &mut result.profiles {
            match id.as_ref() {
                TOGGLE_HIDE_ALL_HOTKEY => add_default_toggle_hide_all(profile),
                // 每个配置方案都打开高亮；颜色与粗细保留用户原来的设置。
                HIGHLIGHT_ACTIVE_CLIENT => profile.overlay.highlight_enabled = true,
                SMALLER_MINIMUM_SIZE => lower_minimum_size(profile),
                _ => {}
            }
        }
    }
    result
}

/// 下限还是旧默认值时换成新默认值；宽高有一个不同就说明用户改过，保持不动。已有缩略图的大小不变。
fn lower_minimum_size(profile: &mut Profile) {
    if profile.thumbnail.minimum_size == PREVIOUS_MINIMUM_SIZE {
        profile.thumbnail.minimum_size = ThumbnailSettings::default().minimum_size;
    }
}

/// 「全部隐藏」还没有任何热键、且默认组合没被这个方案的其他动作占用时，绑定默认热键。
///
/// 用户已经给「全部隐藏」设过热键的，尊重用户的选择不再追加；
/// 默认组合已被别的动作占用时不追加，否则会出现「与某某重复」的提示。
fn add_default_toggle_hide_all(profile: &mut Profile) {
    if !profile.hotkeys.toggle_hide_all.is_empty() {
        return;
    }
    let Some(wanted) = HotkeySpec::parse(DEFAULT_TOGGLE_HIDE_ALL).map(|s| s.hotkey) else {
        return;
    };
    let taken =
        all_hotkey_texts(profile).any(|text| HotkeySpec::parse(text).map(|s| s.hotkey) == Some(wanted));
    if !taken {
        profile.hotkeys.toggle_hide_all = vec![DEFAULT_TOGGLE_HIDE_ALL.to_owned()];
    }
}

/// 配置方案里全部热键字符串（全局热键、循环组、角色直达），用于判断某个组合是否已被占用。
fn all_hotkey_texts(profile: &Profile) -> impl Iterator<Item = &String> {
    let hotkeys = &profile.hotkeys;
    hotkeys
        .toggle_hide_all
        .iter()
        .chain(&hotkeys.minimize_all)
        .chain(&hotkeys.cycle_login_clients)
        .chain(
            profile
                .cycle_groups
                .iter()
                .flat_map(|g| g.forward_hotkeys.iter().chain(&g.backward_hotkeys)),
        )
        .chain(profile.character_hotkeys.values().flatten())
}
