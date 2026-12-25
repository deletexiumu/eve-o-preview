// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「客户端」页调整角色顺序的接线：把界面上的拖动与右键菜单换成 bind 模块的 ClientEdit。
// 顺序的规则在 eveo-core 的 model/character_order.rs，与 macOS 共用用例；这里只负责把界面上的位置解释成去处。

//! 「客户端」页调整角色顺序。

use std::rc::Rc;

use eveo_core::model::character_order;
use slint::{ComponentHandle, Model};

use crate::bind::ClientEdit;
use crate::{ClientsModel, SettingsWindow};

/// 接上「客户端」页调整顺序的回调：把拖动的落点、右键菜单的移动与「恢复按名称排序」换成 [`ClientEdit`] 交给 `on_edit`。
/// 落点按松手那一刻显示的列表解释，换成「放到哪个角色前面」再交出去，之后列表怎么变都不会指错角色。
/// `is_button_down` 报告鼠标键此刻是不是按着，用来发现松开的消息丢了的拖动（见 settings.slint 的 Timer）。
pub fn connect(
    ui: &SettingsWindow,
    is_button_down: impl Fn() -> bool + 'static,
    on_edit: impl Fn(ClientEdit) + 'static,
) {
    let on_edit = Rc::new(on_edit);
    let model = ui.global::<ClientsModel>();
    model.on_button_held(is_button_down);
    model.on_insertion_slot(|y, pitch, count| {
        let count = usize::try_from(count).unwrap_or(0);
        let slot = character_order::insertion_slot(f64::from(y), f64::from(pitch), count);
        i32::try_from(slot).unwrap_or(i32::MAX)
    });
    // 弱引用：回调存在窗口自己的全局里，强引用会让窗口永远不释放。
    let weak = ui.as_weak();
    let edit = Rc::clone(&on_edit);
    model.on_character_dropped(move |name, slot| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let shown: Vec<String> = ui
            .global::<ClientsModel>()
            .get_characters()
            .iter()
            .map(|row| row.name.to_string())
            .collect();
        // 放回原处时没有去处，不产生改动。
        let slot = usize::try_from(slot).unwrap_or(0);
        if let Some(destination) = character_order::destination(slot, &name, &shown) {
            let name = name.to_string();
            edit(ClientEdit::Move { name, destination });
        }
    });
    let edit = Rc::clone(&on_edit);
    model.on_character_stepped(move |name, offset| {
        let name = name.to_string();
        edit(ClientEdit::Step { name, offset });
    });
    model.on_order_reset(move || on_edit(ClientEdit::ResetOrder));
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::{Cell, RefCell};

    use eveo_core::model::{CharacterDestination, Profile};
    use slint::platform::software_renderer::MinimalSoftwareWindow;
    use slint::platform::{PointerEventButton, WindowEvent};

    use super::*;

    /// 手柄中心的横坐标（窗口宽 1040，逻辑像素）：导航宽度加内容区边距再加卡片内的半个手柄。
    const HANDLE_X: std::ops::Range<i32> = 280..420;

    /// 在 (x, y) 按下、移动或松开鼠标左键。
    fn pointer(window: &MinimalSoftwareWindow, kind: &str, x: f32, y: f32) {
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        window.dispatch_event(match kind {
            "press" => WindowEvent::PointerPressed { position, button },
            "move" => WindowEvent::PointerMoved { position },
            _ => WindowEvent::PointerReleased { position, button },
        });
    }

    /// 按住手柄拖到 `to`，不松手。
    fn drag(window: &MinimalSoftwareWindow, x: f32, y: f32, to: f32) {
        pointer(window, "press", x, y);
        pointer(window, "move", x, y + 20.0);
        pointer(window, "move", x, to);
    }

    /// 推进 `count` 次界面的定时器（每次 16 毫秒多一点），也让 changed 回调跑完。
    fn tick(count: usize) {
        for _ in 0..count {
            std::thread::sleep(std::time::Duration::from_millis(17));
            slint::platform::update_timers_and_animations();
        }
    }

    /// 列表现在显示的角色名。
    fn shown(model: &ClientsModel<'_>) -> Vec<String> {
        model.get_characters().iter().map(|row| row.name.into()).collect()
    }

    /// 被打断的拖动：右键、丢了松开的消息、切页、换配置方案。每种之后都不再拖着，下一次拖动照常可用。
    fn check_interrupted(
        ui: &SettingsWindow,
        window: &MinimalSoftwareWindow,
        button_down: &Cell<bool>,
        (x, y): (f32, f32),
    ) {
        let model = ui.global::<ClientsModel>();
        let position = slint::LogicalPosition::new(x, y + 100.0);

        // 拖动中点一下右键：取消，之后松开左键也没有改动。
        drag(window, x, y, y + 100.0);
        let button = PointerEventButton::Right;
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        assert_eq!(model.get_dragging(), "");
        pointer(window, "release", x, y + 100.0);

        // 松开的消息丢了：定时器发现没有键按着，取消；之后只移动鼠标、在别处点一下都不会接着拖。
        drag(window, x, y, y + 100.0);
        assert_eq!(model.get_dragging(), "Alpha");
        button_down.set(false);
        // 刚松开的一瞬间还不取消，留给排在队列里的松开消息。
        tick(3);
        assert_eq!(model.get_dragging(), "Alpha");
        tick(12);
        assert_eq!(model.get_dragging(), "");
        pointer(window, "move", x, y + 130.0);
        assert_eq!(model.get_dragging(), "");
        pointer(window, "press", x + 200.0, y + 130.0);
        pointer(window, "move", x + 200.0, y + 160.0);
        pointer(window, "release", x + 200.0, y + 160.0);
        assert_eq!(model.get_dragging(), "");
        button_down.set(true);

        // 拖动中切页：结束拖动。
        drag(window, x, y, y + 100.0);
        assert_eq!(model.get_dragging(), "Alpha", "取消之后应当还能再拖");
        ui.set_page(1);
        tick(1);
        assert_eq!(model.get_dragging(), "");
        pointer(window, "release", x, y + 100.0);
        ui.set_page(0);
        tick(1);

        // 拖动中换了配置方案：结束拖动，列表换成新方案的。
        drag(window, x, y, y + 100.0);
        assert_eq!(model.get_dragging(), "Alpha");
        let mut other = Profile::make_new("p2", "Other");
        other.hidden_characters.push("Echo".to_owned());
        crate::bind::show_clients(ui, &other, &[], false);
        assert_eq!(model.get_dragging(), "");
        assert_eq!(shown(&model), ["Echo"]);
        pointer(window, "release", x, y + 100.0);
    }

    /// 在真实布局上拖动：按住手柄往下拖，落点随指针变，拖动期间刷新不动列表，松手后给出去处。
    /// 由 bind 的 Slint 用例调用（一个线程只能有一个 Slint 平台）。
    pub(crate) fn check_drag(ui: &SettingsWindow) {
        let edits: Rc<RefCell<Vec<ClientEdit>>> = Rc::default();
        let log = Rc::clone(&edits);
        // 鼠标键的状态由用例指定；软件渲染窗口没有真实的鼠标。
        let button_down = Rc::new(Cell::new(true));
        let button = Rc::clone(&button_down);
        // 改动后在回调里立即刷新列表，与应用相同（应用处理改动与刷新都是同步的）。
        let applied = Rc::new(RefCell::new(None::<Profile>));
        let (target, weak) = (Rc::clone(&applied), ui.as_weak());
        let on_edit = move |edit: ClientEdit| {
            if let (Some(profile), Some(ui)) = (target.borrow_mut().as_mut(), weak.upgrade()) {
                crate::bind::apply_client_edit(profile, &[], &edit);
                crate::bind::show_clients(&ui, profile, &[], false);
            }
            log.borrow_mut().push(edit);
        };
        connect(ui, move || button.get(), on_edit);

        // 四个离线角色，按名称排序。
        let mut profile = Profile::make_new("p1", "Main");
        profile.hidden_characters = ["Alpha", "Bravo", "Charlie", "Delta"].map(str::to_owned).to_vec();
        crate::bind::show_clients(ui, &profile, &[], false);
        let window = crate::screenshot::window().expect("软件渲染窗口");
        window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
        window.set_size(slint::PhysicalSize::new(1040, 760));
        ui.set_page(0);
        ui.show().expect("显示窗口");
        let model = ui.global::<ClientsModel>();

        // 找到第一张卡片的手柄：从上往下、从左往右试着按住拖 5px，直到「正在拖动」的是 Alpha。
        let (x, y) = (200..600)
            .step_by(6)
            .flat_map(|y| HANDLE_X.step_by(6).map(move |x| (x as f32, y as f32)))
            .find(|&(x, y)| {
                pointer(&window, "press", x, y);
                pointer(&window, "move", x, y + 5.0);
                let hit = model.get_dragging() == "Alpha";
                pointer(&window, "release", x, y + 5.0);
                hit
            })
            .expect("没找到 Alpha 的手柄");
        // 只动了 5px 又松开：还在原处，没有改动；拖动状态清掉了。
        assert!(edits.borrow().is_empty());
        assert_eq!(model.get_dragging(), "");

        // 单击手柄不算拖动。
        pointer(&window, "press", x, y);
        pointer(&window, "move", x, y + 2.0);
        assert_eq!(model.get_dragging(), "");
        pointer(&window, "release", x, y + 2.0);

        // 往下拖两行多一点：落在 Charlie 与 Delta 之间。命中点在卡片上沿附近，再加半行保证过了中线。
        pointer(&window, "press", x, y);
        pointer(&window, "move", x, y + 60.0);
        pointer(&window, "move", x, y + 155.0);
        assert_eq!(model.get_dragging(), "Alpha");
        // 拖动期间来了一次刷新，且多了一个角色：列表不动，拖动也不断。
        let mut more = profile.clone();
        more.hidden_characters.push("Aaa".to_owned());
        crate::bind::show_clients(ui, &more, &[], false);
        assert_eq!(model.get_characters().row_count(), 4);
        pointer(&window, "release", x, y + 155.0);
        assert_eq!(model.get_dragging(), "");
        let expected = ClientEdit::Move {
            name: "Alpha".to_owned(),
            destination: CharacterDestination::Before("Delta".to_owned()),
        };
        assert_eq!(edits.borrow_mut().drain(..).collect::<Vec<_>>(), [expected]);
        // 松手后的刷新补上新角色。
        crate::bind::show_clients(ui, &more, &[], false);
        assert_eq!(model.get_characters().row_count(), 5);

        // 角色比一屏多时，按住停在内容区下沿：页面自动往下滚，落点跟着变，能一直拖到最后。
        let many: Vec<String> = (0..20).map(|i| format!("Pilot {i:02}")).collect();
        profile.hidden_characters = many;
        crate::bind::show_clients(ui, &profile, &[], false);
        pointer(&window, "press", x, y);
        pointer(&window, "move", x, y + 60.0);
        pointer(&window, "move", x, 745.0);
        assert_eq!(model.get_dragging(), "Pilot 00");
        tick(150);
        pointer(&window, "release", x, 745.0);
        let expected = ClientEdit::Move {
            name: "Pilot 00".to_owned(),
            destination: CharacterDestination::End,
        };
        assert_eq!(edits.borrow_mut().drain(..).collect::<Vec<_>>(), [expected]);
        pointer(&window, "move", 5.0, 5.0);

        // 松手后列表立即是新顺序，不等下一次刷新。
        profile.hidden_characters = ["Alpha", "Bravo", "Charlie", "Delta"].map(str::to_owned).to_vec();
        crate::bind::show_clients(ui, &profile, &[], false);
        ui.set_page(1);
        tick(1);
        ui.set_page(0);
        tick(1);
        *applied.borrow_mut() = Some(profile.clone());
        drag(&window, x, y, y + 155.0);
        pointer(&window, "release", x, y + 155.0);
        assert_eq!(shown(&model), ["Bravo", "Charlie", "Alpha", "Delta"]);
        *applied.borrow_mut() = None;
        crate::bind::show_clients(ui, &profile, &[], false);
        edits.borrow_mut().clear();

        check_interrupted(ui, &window, &button_down, (x, y));
        assert!(edits.borrow().is_empty(), "被打断的拖动不该产生改动");
        ui.hide().expect("隐藏窗口");
    }
}
