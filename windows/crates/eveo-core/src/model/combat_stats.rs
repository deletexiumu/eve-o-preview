// SPDX-License-Identifier: GPL-3.0-or-later
//
// 战斗统计（缩略图上的 DPS 提示）的设置，对应 macOS 的 Model/CombatStatsSettings.swift。
// 属于配置方案，JSON 路径是 profiles[].combatStats。口径与显示规则见 docs/design-combat-stats.md。
// 与战斗提醒（combatAlert）互不影响：任何一个打开都会读游戏日志。取值范围由配置校验夹取。

/// 统计时长的范围，单位是秒。
pub const COMBAT_STATS_WINDOW_RANGE: (f64, f64) = (5.0, 60.0);
/// 统计文字大小的范围，单位是 DIP（与 macOS 的点相同）。
pub const COMBAT_STATS_FONT_SIZE_RANGE: (f64, f64) = (8.0, 18.0);

config_struct! {
    /// 战斗统计的设置。功能默认关闭。
    pub struct CombatStatsSettings via CombatStatsSettingsRaw {
        /// 是否在缩略图上显示战斗统计，默认 false。
        req enabled: bool = false, "enabled";
        /// 是否显示 DPS，默认 true。
        req show_dps: bool = true, "showDPS";
        /// 是否显示单发伤害 α（统计时长内最大的一次命中），默认 true。
        req show_single_hit: bool = true, "showSingleHit";
        /// 是否显示那次命中的武器图标，默认 true。
        req show_weapon_icon: bool = true, "showWeaponIcon";
        /// 是否显示受到与输出的远程维修，默认 false。
        req show_repairs: bool = false, "showRepairs";
        /// 统计时长，单位是秒，默认 10，范围 5～60。
        req window_seconds: f64 = 10.0, "windowSeconds";
        /// 文字大小，默认 11，范围 8～18。放不下时渲染端会临时缩小。
        req font_size: f64 = 11.0, "fontSize";
    }
}
