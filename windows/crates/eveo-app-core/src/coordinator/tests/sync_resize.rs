// SPDX-License-Identifier: GPL-3.0-or-later
//
// 同步缩放的用例：拖动中其他缩略图跟随、松手一起保存、取消时恢复，以及关闭时互不影响。

use eveo_core::geometry::{ScreenInfo, ScreenRect};
use eveo_core::model::{AppConfig, ThumbnailLayout, WindowId};

use super::{Coordinator, changed_config, config, screens, started, three_characters, window};
use crate::event::{ContextMenuAction, Effect, Event, TrayAction};

/// 打开了同步缩放的配置。Zulu 不在线，单独调过大小。
fn sync_config() -> AppConfig {
    let mut config = config();
    let profile = &mut config.profiles[0];
    profile.thumbnail.sync_resize = true;
    let layout = |x: f64, y: f64, size: Option<(f64, f64)>| ThumbnailLayout {
        x,
        y,
        width: size.map(|s| s.0),
        height: size.map(|s| s.1),
    };
    profile
        .layouts
        .insert("Alpha".to_owned(), layout(16.0, 16.0, None));
    profile
        .layouts
        .insert("Bravo".to_owned(), layout(600.0, 16.0, None));
    profile
        .layouts
        .insert("Charlie".to_owned(), layout(16.0, 500.0, None));
    profile
        .layouts
        .insert("Zulu".to_owned(), layout(900.0, 500.0, Some((300.0, 200.0))));
    config
}

/// 效果里要直接移动的缩略图，按窗口编号排序。
fn moved(effects: &[Effect]) -> Vec<(u64, ScreenRect)> {
    let mut moves: Vec<_> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::MoveThumbnails(moves) => Some(moves),
            _ => None,
        })
        .flatten()
        .map(|(id, frame)| (id.0, *frame))
        .collect();
    moves.sort_by_key(|(id, _)| *id);
    moves
}

/// 开始拖动 Alpha，再拖到 `frame`，返回拖动中的效果。
fn drag(coordinator: &mut Coordinator, frame: ScreenRect) -> Vec<Effect> {
    coordinator.handle(Event::DragBegan(WindowId(1)), 2.0);
    coordinator.handle(
        Event::DragMoved {
            id: WindowId(1),
            frame,
        },
        2.1,
    )
}

/// 最近一次规划里每个缩略图的 frame。
fn frames(coordinator: &Coordinator) -> Vec<ScreenRect> {
    coordinator
        .last_plan()
        .presentations
        .iter()
        .map(|p| p.frame)
        .collect()
}

#[test]
/// 拖动中其他缩略图（包括登录界面）变成同样大小、位置不变，配置还没改；
/// 期间的轮询不会把它们改回去；松手后全部角色一起保存，不在线的也一样，规划与拖动中看到的相同。
fn others_follow_and_are_saved_together() {
    let mut windows = three_characters();
    windows.push(window(4, 104, "EVE"));
    let mut coordinator = started(sync_config(), windows.clone());
    let target = ScreenRect::new(16.0, 16.0, 480.0, 270.0);
    let effects = drag(&mut coordinator, target);
    let expected = vec![
        (2, ScreenRect::new(600.0, 16.0, 480.0, 270.0)),
        (3, ScreenRect::new(16.0, 500.0, 480.0, 270.0)),
        (4, ScreenRect::new(5.0, 40.0, 480.0, 270.0)),
    ];
    assert_eq!(moved(&effects), expected);
    assert!(changed_config(&effects).is_none());

    // 每秒一次的兜底轮询可能正好落在拖动中。
    // 拖动中的轮询：四个窗口都在交互中，窗口管理器不改它们的 frame。
    coordinator.handle(Event::WindowsPolled(windows), 2.5);
    assert_eq!(coordinator.session().interacting_windows.len(), 4);

    let effects = coordinator.handle(
        Event::DragEnded {
            id: WindowId(1),
            frame: target,
        },
        3.0,
    );
    // 不在线的 Zulu 也改了大小，位置不变。
    let layouts = &changed_config(&effects).unwrap().profiles[0].layouts;
    for (name, layout) in layouts {
        assert_eq!(
            (layout.width, layout.height),
            (Some(480.0), Some(270.0)),
            "{name}"
        );
    }
    assert_eq!((layouts["Zulu"].x, layouts["Zulu"].y), (900.0, 500.0));
    assert!(coordinator.session().interacting_windows.is_empty());
    // 松手后的规划与拖动中最后看到的一致，不会跳动。
    let after: Vec<ScreenRect> = frames(&coordinator);
    assert_eq!(after[0], target);
    assert_eq!(after[1..], expected.iter().map(|(_, f)| *f).collect::<Vec<_>>());
}

#[test]
/// 只移动不缩放：其他缩略图不动，也不改它们单独调过的大小。
fn moving_does_not_sync() {
    let mut coordinator = started(sync_config(), three_characters());
    // 尺寸与默认尺寸相同，只有位置变了。
    let target = ScreenRect::new(100.0, 200.0, 384.0, 216.0);
    assert!(moved(&drag(&mut coordinator, target)).is_empty());
    let effects = coordinator.handle(
        Event::DragEnded {
            id: WindowId(1),
            frame: target,
        },
        3.0,
    );
    let layouts = &changed_config(&effects).unwrap().profiles[0].layouts;
    assert_eq!((layouts["Alpha"].x, layouts["Alpha"].width), (100.0, None));
    assert_eq!(layouts["Zulu"].width, Some(300.0));
}

#[test]
/// 放大后又拖回原来大小：已经跟着动过的缩略图也回到原来大小。
fn returning_to_original_size_moves_others_back() {
    let mut coordinator = started(sync_config(), three_characters());
    // 先放大一次，让其他缩略图跟着动过。
    let before = frames(&coordinator);
    drag(&mut coordinator, ScreenRect::new(16.0, 16.0, 480.0, 270.0));
    let effects = coordinator.handle(
        Event::DragMoved {
            id: WindowId(1),
            frame: before[0],
        },
        2.2,
    );
    assert_eq!(moved(&effects), vec![(2, before[1]), (3, before[2])]);
}

#[test]
/// 拖动被取消，或拖着的缩略图被隐藏：放开全部跟随的窗口，重新按原来的配置摆放，不保存。
fn cancelled_drag_releases_others() {
    for event in [
        Event::DragCancelled(WindowId(1)),
        Event::Tray(TrayAction::ToggleHideAll),
    ] {
        let mut coordinator = started(sync_config(), three_characters());
        let before = frames(&coordinator);
        drag(&mut coordinator, ScreenRect::new(16.0, 16.0, 480.0, 270.0));
        let effects = coordinator.handle(event, 2.5);
        assert!(coordinator.session().interacting_windows.is_empty());
        // 呈现要重新发出，窗口管理器才会把窗口移回去。
        let restored = effects.iter().any(|e| {
            matches!(e, Effect::ApplyPresentations { presentations, interacting, .. }
                if interacting.is_empty()
                    && presentations.iter().map(|p| p.frame).collect::<Vec<_>>() == before)
        });
        assert!(restored);
        assert!(changed_config(&effects).is_none());
    }
}

#[test]
/// 开关关闭（默认）：缩放一个不影响其他的；之后新开的角色沿用调好的尺寸，并存进它的记录。
fn disabled_sync_only_affects_new_windows() {
    let mut coordinator = started(config(), vec![window(1, 101, "EVE - Alpha")]);
    let target = ScreenRect::new(16.0, 16.0, 480.0, 270.0);
    assert!(moved(&drag(&mut coordinator, target)).is_empty());
    coordinator.handle(
        Event::DragEnded {
            id: WindowId(1),
            frame: target,
        },
        3.0,
    );
    // Bravo 第一次出现，配置里没有它的记录。
    let windows = vec![window(1, 101, "EVE - Alpha"), window(2, 102, "EVE - Bravo")];
    let effects = coordinator.handle(Event::WindowsPolled(windows), 4.0);
    let layout = &changed_config(&effects).unwrap().profiles[0].layouts["Bravo"];
    assert_eq!((layout.width, layout.height), (Some(480.0), Some(270.0)));
    assert_eq!(frames(&coordinator)[1].width, 480.0);
}

#[test]
/// 右键「恢复默认尺寸」：打开了同步缩放时全部角色一起恢复，大小保持一致。
fn reset_size_applies_to_all_when_synced() {
    let mut coordinator = started(sync_config(), three_characters());
    let target = ScreenRect::new(16.0, 16.0, 480.0, 270.0);
    drag(&mut coordinator, target);
    coordinator.handle(
        Event::DragEnded {
            id: WindowId(1),
            frame: target,
        },
        3.0,
    );
    coordinator.handle(
        Event::ContextMenu {
            id: WindowId(2),
            action: ContextMenuAction::ResetSize,
        },
        4.0,
    );
    let layouts = &coordinator.profile().layouts;
    assert!(layouts.values().all(|l| l.width.is_none() && l.height.is_none()));
}

#[test]
/// 两块缩放不同的屏幕：同步的是逻辑尺寸。在 100% 屏上缩放，150% 屏上的缩略图按 1.5 倍的像素跟随。
fn follows_logical_size_across_scales() {
    let mut screens = screens();
    screens.push(ScreenInfo {
        frame: ScreenRect::new(1920.0, 0.0, 2880.0, 1620.0),
        visible_frame: ScreenRect::new(1920.0, 0.0, 2880.0, 1560.0),
        scale: 1.5,
        size_scale: 1.5,
        is_main: false,
    });
    // Bravo 放到右边那块 150% 的屏幕上。
    let mut config = sync_config();
    let bravo = config.profiles[0].layouts.get_mut("Bravo").unwrap();
    (bravo.x, bravo.y) = (2500.0, 100.0);
    let mut coordinator = Coordinator::new(config, screens);
    coordinator.handle(Event::Started, 1.0);
    coordinator.handle(Event::WindowsPolled(three_characters()), 1.1);
    let effects = drag(&mut coordinator, ScreenRect::new(16.0, 16.0, 480.0, 270.0));
    assert_eq!(
        moved(&effects)[0],
        (2, ScreenRect::new(2500.0, 100.0, 720.0, 405.0))
    );
}
