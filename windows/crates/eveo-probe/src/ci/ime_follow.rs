// SPDX-License-Identifier: GPL-3.0-or-later
//
// 输入法候选框跟随的集成检查（docs/design-ime-follow.md 第 6 节）。CI 的机器上没有中文输入法，用一个假窗口代替候选窗：
// 类名是探针专用的前缀，由另一个进程（假客户端程序换个类名）创建。核对的是平台层的整条路径：
// 前台判断、读鼠标、锚点、别的进程的窗口事件、跨进程移动。输入法本身的行为只能在真机上看。
// 顺序：激活一个假客户端 → 在它中间单击 → 把假候选窗挪开 → 它应被移到单击位置旁边；
// 从别处拖动一次 → 位置不变；换一个没有单击过的客户端 → 借用同样的相对位置；切到不是客户端的窗口后再挪 → 不应被移动。

//! `eveo-probe ci` 的候选框跟随检查。

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use eveo_core::geometry::{ScreenPoint, ScreenRect, nearest_screen};
use eveo_core::ime_follow::{candidate_area, candidate_origin};
use eveo_core::model::EveClient;
use eveo_platform_win::discovery::{ClientFilter, top_level_windows};
use eveo_platform_win::ime_follow::{ImeFollow, ImeFollowOptions};
use eveo_platform_win::message_loop::pump_for;
use eveo_platform_win::{activation, hwnd, screens};
use serde_json::json;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
    SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetCursorPos, SetWindowPos,
};

use super::{Report, rect_json};

/// 假候选窗的类名。
const CANDIDATE_CLASS: &str = "EVEOProbe.Candidate.v1";
/// 等跟随线程反应的时间。
const SETTLE: Duration = Duration::from_millis(400);
/// 按下与松开之间的时间：比读鼠标的间隔长，像真人的一次单击。
const HOLD: Duration = Duration::from_millis(80);

/// 运行检查。
pub(super) fn check(fake: &Path, clients: &[EveClient], report: &mut Report) {
    let spawned = Command::new(fake)
        .args(["--title", "probe candidate", "--class", CANDIDATE_CLASS])
        .args(["--x", "10", "--y", "10", "--width", "300", "--height", "40"])
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            report.check("启动假候选窗", false, true, json!({"error": error.to_string()}));
            return;
        }
    };
    pump_for(Duration::from_millis(1500));
    let options = ImeFollowOptions {
        filter: ClientFilter::default(),
        candidate_prefix: CANDIDATE_CLASS.to_owned(),
        // 假候选窗没有阴影窗；前缀写成不会出现的类名。
        shadow_prefix: "EVEOProbe.Shadow.".to_owned(),
        requires_ime_layout: false,
    };
    match ImeFollow::start(options) {
        Ok(follow) => {
            // 第一个假客户端露在最外面的部分最少，激活后在最前，点得到。
            follow_click(&clients[0], &clients[1], &follow, report);
        }
        Err(error) => report.check("启动候选框跟随", false, true, json!({"error": error})),
    }
    // 只结束自己启动的这个进程。
    let _ = child.kill();
    let _ = child.wait();
}

/// 单击、拖动、切换前台三种情形。
fn follow_click(client: &EveClient, other: &EveClient, follow: &ImeFollow, report: &mut Report) {
    let activated = activation::activate(client.id).succeeded();
    pump_for(SETTLE);
    // 点客户区中间偏下：避开标题栏，也避开屏幕边缘的夹取。
    let Some(client_frame) = frame_of(client.id.0) else {
        report.check("读假客户端的位置", false, true, json!({}));
        return;
    };
    let center = client_frame.center();
    let click = ScreenPoint::new(center.x.round(), center.y.round());
    press_and_release(click, click);
    pump_for(SETTLE);

    let expected = expected_origin(click, client_frame);
    let placed = nudge_candidate();
    let ok = near(placed, expected);
    report.check(
        "候选框移到单击的位置旁边",
        activated && ok,
        true,
        json!({
            "click": [click.x, click.y], "actual": placed.map(rect_json),
            "expected": expected.map(|p| [p.x, p.y]), "events": format!("{:?}", follow.drain()),
        }),
    );

    // 从另一处拖动 60 像素：不算单击，候选框仍跟着上一次单击。起点不同，误判成单击就会看出来。
    let from = ScreenPoint::new(click.x - 120.0, click.y - 80.0);
    press_and_release(from, ScreenPoint::new(from.x + 60.0, from.y));
    pump_for(SETTLE);
    let placed = nudge_candidate();
    report.check(
        "拖动之后候选框仍在上次单击的位置",
        near(placed, expected),
        true,
        json!({"actual": placed.map(rect_json), "expected": expected.map(|p| [p.x, p.y])}),
    );

    // 另一个同样大小的客户端没有单击过：借用最近一次的相对位置。
    let _ = activation::activate(other.id);
    pump_for(SETTLE);
    let borrowed = frame_of(other.id.0).and_then(|frame| {
        // 两个假客户端的边框相同，用外框的偏移换算即可。
        let point = ScreenPoint::new(
            frame.x + (click.x - client_frame.x),
            frame.y + (click.y - client_frame.y),
        );
        expected_origin(point, frame)
    });
    let placed = nudge_candidate();
    report.check(
        "没有单击过的客户端借用同样大小客户端的位置",
        near(placed, borrowed),
        true,
        json!({"actual": placed.map(rect_json), "expected": borrowed.map(|p| [p.x, p.y])}),
    );

    // 不是客户端的窗口在前台（借假候选窗自己：类名不同，不算客户端）：不许动任何窗口。
    let outside = candidate().map(eveo_core::model::WindowId);
    let left_client = outside.is_some_and(|id| activation::activate(id).succeeded());
    pump_for(SETTLE);
    let untouched = nudge_candidate();
    report.check(
        "客户端不在前台时不移动候选框",
        left_client && near(untouched, Some(ScreenPoint::new(3.0, 3.0))),
        true,
        json!({"activated": left_client, "actual": untouched.map(rect_json)}),
    );
    // 后面的检查要求第二个假客户端不在前台，把第一个换回来。
    let _ = activation::activate(client.id);
    pump_for(SETTLE);
}

/// 按规则算出的候选框左上角。
fn expected_origin(anchor: ScreenPoint, window: ScreenRect) -> Option<ScreenPoint> {
    let frame = candidate_frame()?;
    let screens = screens::screens();
    let scale = nearest_screen(&screens, anchor)?.scale;
    let area = candidate_area(anchor, window, &screens)?;
    Some(candidate_origin(anchor, frame.size(), area, scale))
}

/// 把假候选窗挪到左上角（模拟输入法把它放回原处），等跟随线程反应后返回它的位置。
fn nudge_candidate() -> Option<ScreenRect> {
    let window = candidate()?;
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    // SAFETY: 假候选窗由探针启动的进程创建；不改大小、层级与激活状态。
    let _ = unsafe { SetWindowPos(hwnd(eveo_core::model::WindowId(window)), None, 3, 3, 0, 0, flags) };
    pump_for(SETTLE);
    candidate_frame()
}

/// 假候选窗的句柄。
fn candidate() -> Option<u64> {
    top_level_windows()
        .into_iter()
        .find(|w| w.class_name == CANDIDATE_CLASS)
        .map(|w| w.hwnd)
}

/// 假候选窗的外框。
fn candidate_frame() -> Option<ScreenRect> {
    frame_of(candidate()?)
}

/// 一个顶层窗口的外框。
fn frame_of(window: u64) -> Option<ScreenRect> {
    top_level_windows()
        .into_iter()
        .find(|w| w.hwnd == window)
        .map(|w| w.frame)
}

/// 左上角是否相差不超过 2 像素（取整与 1 像素的到位误差）。
fn near(actual: Option<ScreenRect>, expected: Option<ScreenPoint>) -> bool {
    matches!((actual, expected), (Some(a), Some(e)) if (a.x - e.x).abs() <= 2.0 && (a.y - e.y).abs() <= 2.0)
}

/// 在 `from` 按下左键，移到 `to` 松开。
fn press_and_release(from: ScreenPoint, to: ScreenPoint) {
    // SAFETY: 只移动指针；坐标在假客户端的客户区里。
    let _ = unsafe { SetCursorPos(from.x as i32, from.y as i32) };
    pump_for(HOLD);
    send_button(MOUSEEVENTF_LEFTDOWN);
    pump_for(HOLD);
    // SAFETY: 同上。
    let _ = unsafe { SetCursorPos(to.x as i32, to.y as i32) };
    pump_for(HOLD);
    send_button(MOUSEEVENTF_LEFTUP);
    pump_for(HOLD);
}

/// 送一个鼠标按键事件，位置是指针当前所在处。
fn send_button(flags: MOUSE_EVENT_FLAGS) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    // SAFETY: 数组在调用期间有效，结构大小如实给出。
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}
