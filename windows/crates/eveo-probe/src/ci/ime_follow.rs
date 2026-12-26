// SPDX-License-Identifier: GPL-3.0-or-later
//
// 输入法候选框跟随的集成检查（docs/design-ime-follow.md 第 6 节）。CI 的机器上不装中文输入法，核对的是平台层的整条路径：
// 前台判断、读鼠标、锚点、跨进程的系统消息。做法是问假客户端它的输入法上下文里现在是什么位置，
// 这些值只可能是跟随线程送过去的。各输入法怎样按位置摆放候选框，只能在装了输入法的机器上看。
// 顺序：激活一个假客户端 → 还没单击过，应是左下角 → 在它中间单击，应是单击的位置；从别处拖动一次 → 不变；
// 换一个没有单击过的客户端 → 借用同样的相对位置；
// 切到不是客户端的窗口 → 不再向客户端发任何东西。

//! `eveo-probe ci` 的候选框跟随检查。

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use eveo_core::geometry::{ScreenPoint, ScreenRect, nearest_screen};
use eveo_core::ime_follow::{ImePosition, default_anchor, ime_position};
use eveo_core::model::{EveClient, WindowId};
use eveo_platform_win::discovery::top_level_windows;
use eveo_platform_win::ime_follow::{ImeFollow, ImeFollowOptions};
use eveo_platform_win::message_loop::pump_for;
use eveo_platform_win::{activation, hwnd, screens};
use serde_json::json;
use windows::Win32::Foundation::{LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
    SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, SendMessageW, SetCursorPos, WM_APP};

use super::Report;

/// 问假客户端输入法上下文里的位置，与 `eveo-fake-client` 的同名常量一致。
const QUERY_IME: u32 = WM_APP + 0x51;
/// 让假客户端清空组字位置。
const RESET_ITEM: usize = 9;
/// 不是客户端的窗口用的类名。
const OTHER_CLASS: &str = "EVEOProbe.Other.v1";
/// 等跟随线程反应的时间。
const SETTLE: Duration = Duration::from_millis(400);
/// 按下与松开之间的时间：比读鼠标的间隔长，像真人的一次单击。
const HOLD: Duration = Duration::from_millis(80);

/// 运行检查。
pub(super) fn check(fake: &Path, clients: &[EveClient], report: &mut Report) {
    let options = ImeFollowOptions {
        requires_ime_layout: false,
        ..ImeFollowOptions::default()
    };
    match ImeFollow::start(options) {
        // 第一个假客户端露在最外面的部分最少，激活后在最前，点得到。
        Ok(follow) => {
            follow_click(&clients[0], &clients[1], &follow, report);
            leave_client(fake, &clients[0], report);
        }
        Err(error) => report.check("启动候选框跟随", false, true, json!({"error": error})),
    }
}

/// 没有单击、单击、拖动、切换客户端四种情形。
fn follow_click(client: &EveClient, other: &EveClient, follow: &ImeFollow, report: &mut Report) {
    let activated = activation::activate(client.id).succeeded();
    pump_for(SETTLE);
    let (Some(frame), Some(other_frame)) = (client_frame(client), client_frame(other)) else {
        report.check("读假客户端的位置", false, true, json!({}));
        return;
    };
    let mut verify = |name: &str, target: &EveClient, frame: ScreenRect, anchor: ScreenPoint| {
        let (actual, expected) = (ime_context(target), expected_points(anchor, frame));
        report.check(
            name,
            activated && Some(actual) == expected,
            true,
            json!({
                "anchor": [anchor.x, anchor.y], "actual": actual, "expected": expected,
                "events": format!("{:?}", follow.drain()),
            }),
        );
    };

    let scale = nearest_screen(&screens::screens(), frame.center()).map_or(1.0, |s| s.scale);
    verify(
        "没有单击过时把左下角告诉系统",
        client,
        frame,
        default_anchor(frame, scale),
    );

    let center = frame.center();
    let click = ScreenPoint::new(center.x.round(), center.y.round());
    press_and_release(click, click);
    pump_for(SETTLE);
    verify("把单击的位置告诉系统", client, frame, click);

    // 从另一处拖动 60 像素：不算单击，位置仍是上一次单击。起点不同，误判成单击就会看出来。
    let from = ScreenPoint::new(click.x - 120.0, click.y - 80.0);
    press_and_release(from, ScreenPoint::new(from.x + 60.0, from.y));
    pump_for(SETTLE);
    verify("拖动之后位置不变", client, frame, click);

    // 另一个同样大小的客户端没有单击过：借用最近一次的相对位置。
    let _ = activation::activate(other.id);
    pump_for(SETTLE);
    let borrowed = ScreenPoint::new(
        other_frame.x + (click.x - frame.x),
        other_frame.y + (click.y - frame.y),
    );
    verify(
        "没有单击过的客户端借用同样大小客户端的位置",
        other,
        other_frame,
        borrowed,
    );
    // 后面的检查要求第二个假客户端不在前台，把第一个换回来。
    let _ = activation::activate(client.id);
    pump_for(SETTLE);
}

/// 不是客户端的窗口在前台时，过一次保活的间隔也不向客户端发消息。
fn leave_client(fake: &Path, client: &EveClient, report: &mut Report) {
    // 同一个程序换个类名，就不算客户端。
    let spawned = Command::new(fake)
        .args(["--title", "probe other", "--class", OTHER_CLASS])
        .args(["--x", "10", "--y", "10", "--width", "300", "--height", "200"])
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            report.check(
                "启动非客户端窗口",
                false,
                true,
                json!({"error": error.to_string()}),
            );
            return;
        }
    };
    pump_for(Duration::from_millis(1500));
    let other = top_level_windows()
        .into_iter()
        .find(|w| w.class_name == OTHER_CLASS);
    let left = other.is_some_and(|w| activation::activate(WindowId(w.hwnd)).succeeded());
    pump_for(SETTLE);
    // 清掉之前送到的位置，再等过一次保活（2 秒）。
    let _ = query(client, RESET_ITEM);
    pump_for(Duration::from_millis(2_500));
    let quiet = query(client, 0);
    // 回到客户端：又会送到。
    let _ = activation::activate(client.id);
    pump_for(SETTLE);
    let resumed = query(client, 0);
    report.check(
        "客户端不在前台时不发消息，回来后恢复",
        left && quiet == [0, 0] && resumed != [0, 0],
        true,
        json!({"activated": left, "quiet": quiet, "resumed": resumed}),
    );
    // 只结束自己启动的这个进程。
    let _ = child.kill();
    let _ = child.wait();
    pump_for(SETTLE);
}

/// 问假客户端一项位置。
fn query(client: &EveClient, item: usize) -> [i32; 2] {
    // SAFETY: 假客户端由探针启动，这条消息不带指针。
    let packed = unsafe { SendMessageW(hwnd(client.id), QUERY_IME, Some(WPARAM(item)), Some(LPARAM(0))) }.0;
    [packed as i32, (packed as i64 >> 32) as i32]
}

/// 组字位置、候选框位置、避让范围的左上角与右下角，客户区坐标。
type Points = [[i32; 2]; 4];

/// 假客户端的输入法上下文里现在的位置。
fn ime_context(client: &EveClient) -> Points {
    [0, 1, 2, 3].map(|item| query(client, item))
}

/// 锚点是 `anchor` 时应当送到的位置。假客户端与探针的 DPI 感知方式相同，不用换算单位。
fn expected_points(anchor: ScreenPoint, frame: ScreenRect) -> Option<Points> {
    let screens = screens::screens();
    let screen = nearest_screen(&screens, anchor)?;
    let ImePosition {
        composition,
        candidate,
        exclude,
    } = ime_position(anchor, screen.visible_frame, screen.scale, false);
    let local = |x: f64, y: f64| [(x - frame.x).round() as i32, (y - frame.y).round() as i32];
    Some([
        local(composition.x, composition.y),
        local(candidate.x, candidate.y),
        local(exclude.min_x(), exclude.min_y()),
        local(exclude.max_x(), exclude.max_y()),
    ])
}

/// 客户区的屏幕矩形。
fn client_frame(client: &EveClient) -> Option<ScreenRect> {
    let window = hwnd(client.id);
    let (mut rect, mut origin) = (RECT::default(), POINT::default());
    // SAFETY: 两个输出位置都有效；句柄无效时返回错误。
    unsafe {
        GetClientRect(window, &mut rect).ok()?;
        ClientToScreen(window, &mut origin).ok().ok()?;
    }
    Some(ScreenRect::new(
        f64::from(origin.x),
        f64::from(origin.y),
        f64::from(rect.right),
        f64::from(rect.bottom),
    ))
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
