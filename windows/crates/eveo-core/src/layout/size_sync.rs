// SPDX-License-Identifier: GPL-3.0-or-later
//
// 缩略图尺寸的共用规则，对应 macOS 的 Layout/ThumbnailSizeUnifier.swift：
// - 把全部角色的尺寸记录改成同一个值：「统一尺寸」按钮与「同步缩放」（thumbnail.syncResize）都用它。
// - 新窗口（没有布局记录的角色、登录界面）用多大：沿用当前窗口已调好的尺寸，都没调过才用默认尺寸。
// 这里的宽高都是配置里的逻辑尺寸，按屏幕缩放换算是 resolver 的事。

//! 统一尺寸与新窗口的尺寸。

use std::collections::BTreeSet;

use crate::geometry::ScreenSize;
use crate::model::{EveClient, Profile, ThumbnailLayout};

/// 把全部角色（包括不在线的）记录里的宽高改成同一个值，位置不变；`None` 表示回到默认尺寸。
/// 没有记录的角色不会新建记录：它们第一次出现时由 [`new_window_size`] 决定尺寸。
pub fn set_all_sizes(profile: &mut Profile, width: Option<f64>, height: Option<f64>) {
    for layout in profile.layouts.values_mut() {
        layout.width = width;
        layout.height = height;
    }
}

/// 新窗口沿用的尺寸；`None` 表示用默认尺寸。
///
/// 1. 有在线的角色已有布局记录时只看它们，否则（例如开的是第一个客户端）看全部记录。
/// 2. 其中没有一个单独调过大小时返回 `None`。
/// 3. 调过的里面取出现最多的尺寸（四舍五入到整数后比较，手工拖出来的常差零点几）；
///    一样多时取角色名排在最前面的那个，结果不随客户端的顺序变化。
pub fn new_window_size(clients: &[EveClient], profile: &Profile) -> Option<ScreenSize> {
    // 同名的多个客户端只算一次，顺便按角色名排好序。
    let online: BTreeSet<&str> = clients.iter().filter_map(|c| c.character_name()).collect();
    let mut pool: Vec<&ThumbnailLayout> = online
        .into_iter()
        .filter_map(|name| profile.layouts.get(name))
        .collect();
    if pool.is_empty() {
        pool = profile.layouts.values().collect();
    }
    let default = profile.thumbnail.default_size;
    // 在线角色的大小是用户此刻看得到的，比早先存下、现在没开的角色更能代表「当前的尺寸」；
    // 所以在线角色都没调过大小时就用默认尺寸，不再去看不在线的记录。
    // 每种尺寸一项：第一次出现时的精确值与出现次数，按第一次出现的先后排列。
    let mut groups: Vec<(ScreenSize, usize)> = Vec::new();
    for layout in pool {
        // 宽高都没有就是没单独调过；手改配置只写了一个时，缺的那个按默认尺寸算。
        if layout.width.is_none() && layout.height.is_none() {
            continue;
        }
        let size = ScreenSize::new(
            layout.width.unwrap_or(default.width),
            layout.height.unwrap_or(default.height),
        );
        match groups.iter_mut().find(|(known, _)| same_size(*known, size)) {
            Some((_, count)) => *count += 1,
            None => groups.push((size, 1)),
        }
    }
    // 只在严格更多时才换，一样多时留下先出现的。
    groups
        .into_iter()
        .reduce(|best, next| if next.1 > best.1 { next } else { best })
        .map(|(size, _)| size)
}

/// 四舍五入到整数后相同。松手时存两位小数，手工把两个窗口拖成「一样大」通常也会差一点。
fn same_size(a: ScreenSize, b: ScreenSize) -> bool {
    a.width.round() == b.width.round() && a.height.round() == b.height.round()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一个配置方案，`(角色名, 尺寸)`；尺寸为 `None` 表示没单独调过。
    fn profile(entries: &[(&str, Option<(f64, f64)>)]) -> Profile {
        let mut profile = Profile::default();
        for (name, size) in entries {
            profile.layouts.insert(
                (*name).to_owned(),
                ThumbnailLayout {
                    x: 10.0,
                    y: 20.0,
                    width: size.map(|s| s.0),
                    height: size.map(|s| s.1),
                },
            );
        }
        profile
    }

    /// 没有在线客户端时看全部记录：取最多的；一样多时取角色名靠前的；都没调过时用默认尺寸。
    /// 在线客户端优先的规则由 shared/fixtures/planner 的用例核对。
    #[test]
    fn picks_most_common_size() {
        // 三种写法：两种几乎一样大，一种明显更小。
        let big = Some((500.0, 280.0));
        // 与 big 只差零点几，算同一种，返回先出现的精确值。
        let near = Some((500.3, 279.8));
        let small = Some((320.0, 180.0));
        let size = |entries: &[(&str, Option<(f64, f64)>)]| new_window_size(&[], &profile(entries));
        assert_eq!(
            size(&[("A", small), ("B", big), ("C", near)]),
            Some(ScreenSize::new(500.0, 280.0))
        );
        assert_eq!(
            size(&[("A", small), ("B", big)]),
            Some(ScreenSize::new(320.0, 180.0))
        );
        // 没调过的不参与比较，哪怕它们更多。
        assert_eq!(
            size(&[("A", None), ("B", None), ("C", big)]),
            Some(ScreenSize::new(500.0, 280.0))
        );
        assert_eq!(size(&[("A", None)]), None);
        assert_eq!(size(&[]), None);
    }

    /// 全部改成同一个尺寸，再全部改回默认；位置始终不变，不新建记录。
    #[test]
    fn sets_every_layout() {
        let mut profile = profile(&[("A", None), ("B", Some((320.0, 180.0)))]);
        set_all_sizes(&mut profile, Some(500.0), Some(280.0));
        for layout in profile.layouts.values() {
            assert_eq!((layout.width, layout.height), (Some(500.0), Some(280.0)));
            assert_eq!((layout.x, layout.y), (10.0, 20.0));
        }
        set_all_sizes(&mut profile, None, None);
        assert!(
            profile
                .layouts
                .values()
                .all(|l| l.width.is_none() && l.height.is_none())
        );
        assert_eq!(profile.layouts.len(), 2);
    }
}
