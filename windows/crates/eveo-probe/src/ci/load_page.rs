// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「帧率与负载」页的端到端检查（docs/design-fps-limit.md 第 7 节）：启动真正的 eve-o-preview.exe，
// 打开这一页看十几秒，核对曲线真的画了出来，也就是后台线程读到了假客户端的占用。
// - 页面用环境变量 EVEO_DEBUG_SETTINGS_PAGE 指定，窗口靠启动第二个实例打开（单实例的唤醒）；
// - 运行器没有支持限帧的显卡，限帧的开关是灰的，对比不在这里核对；GPU 一列显示「—」；
// - 存一张截图（load-page.bmp），排版由人看。

//! `eveo-probe ci --app` 的「帧率与负载」页检查。

use std::path::Path;
use std::process::{Child, Command};
use std::time::Duration;

use eveo_core::geometry::ScreenRect;
use eveo_platform_win::discovery::top_level_windows;
use eveo_platform_win::message_loop::pump_for;
use eveo_platform_win::screenshot::Screenshot;
use serde_json::{Value, json};

use super::Report;
use super::app::{park_cursor, wait_for};

/// 这一页的页号，与 settings.slint 一致。
const PAGE: &str = "10";
/// 看多久：每秒一个点，十几个点的曲线已经够宽。
const WATCH: Duration = Duration::from_secs(12);
/// 曲线的颜色（theme.slint 的强调色，亮色与暗色各一种）。
const LINE_COLORS: [(u8, u8, u8); 2] = [(0x00, 0x5f, 0xb8), (0x60, 0xcd, 0xff)];
/// 取色的容差（每个通道）。
const TOLERANCE: i32 = 24;
/// 曲线至少有这么多像素。线粗 2 像素，十个点约 20 像素宽；没有曲线时右半边没有这种颜色。
const MINIMUM_PIXELS: usize = 20;

/// 跑一次检查。`base` 是冒烟检查里应用自己写出的配置。
pub(super) fn check(app: &Path, base: &Value, out: &Path, report: &mut Report) {
    let data = out.join("appdata-load");
    let _ = std::fs::remove_dir_all(&data);
    let result = prepare(base, &data).and_then(|()| {
        park_cursor();
        let mut child = launch(app, &data)?;
        observe(app, &data, child.id(), out, report);
        // 与其他检查一样强制结束：这一轮的数据目录用完就不再读。
        let _ = child.kill();
        child.wait()
    });
    if let Err(error) = result {
        let detail = json!({"error": error.to_string()});
        report.check("「帧率与负载」页能运行", false, true, detail);
    }
}

/// 写配置：隐藏角色的缩略图，它们总在最前，会挡住设置窗口。客户端本身照样在列表里。
fn prepare(base: &Value, data: &Path) -> std::io::Result<()> {
    let mut config = base.clone();
    for profile in config["profiles"].as_array_mut().into_iter().flatten() {
        profile["hiddenCharacters"] = json!(["Test Pilot 1", "Test Pilot 2", "Test Pilot 3"]);
        // 登录界面的客户端不能按名字隐藏，挪到窗口左下角的空白处。
        profile["loginPosition"] = json!({"x": 0, "y": 600});
    }
    let directory = data.join("EVE-O Preview");
    std::fs::create_dir_all(&directory)?;
    std::fs::write(directory.join("config.json"), config.to_string())
}

/// 启动应用，数据放在 `data` 下，设置窗口固定打开这一页。
fn launch(app: &Path, data: &Path) -> std::io::Result<Child> {
    Command::new(app)
        .arg("--background")
        .env("APPDATA", data)
        .env("LOCALAPPDATA", data.join("local"))
        .env("EVEO_LANG", "zh")
        .env("EVEO_DEBUG_SETTINGS_PAGE", PAGE)
        .spawn()
}

/// 打开设置窗口，等一段时间后截图，核对曲线。
fn observe(app: &Path, data: &Path, pid: u32, out: &Path, report: &mut Report) {
    // 等应用建好单实例的窗口，再起第二个实例让它打开设置窗口。
    pump_for(Duration::from_secs(3));
    if let Ok(mut second) = launch(app, data) {
        let _ = wait_for(Duration::from_secs(5), || second.try_wait().ok().flatten());
        // 正常情况下它已经自己退出，这里只防它没认出已有实例。
        let _ = second.kill();
        let _ = second.wait();
    }
    let window = wait_for(Duration::from_secs(10), || settings_frame(pid));
    report.check(
        "打开「帧率与负载」页",
        window.is_some(),
        true,
        json!({"frame": window.map(|f| [f.x, f.y, f.width, f.height])}),
    );
    let Some(frame) = window else {
        return;
    };
    // 第一次采样只建基线，之后每秒一个点。
    pump_for(WATCH);
    let shot = Screenshot::capture().ok();
    if let Some(shot) = &shot {
        let _ = shot.write_bmp(&out.join("load-page.bmp"));
    }
    let pixels = shot.map_or(0, |shot| line_pixels(&shot, &frame));
    report.check(
        "「帧率与负载」页画出了负载曲线（截图取色）",
        pixels >= MINIMUM_PIXELS,
        true,
        json!({"pixels": pixels, "minimum": MINIMUM_PIXELS}),
    );
}

/// 应用的设置窗口：它的可见窗口里最大、而且够大的那个。
///
/// 不按类名或标题认：类名由窗口库决定，标题随界面语言变。缩略图与托盘的窗口都比这小得多。
fn settings_frame(pid: u32) -> Option<ScreenRect> {
    top_level_windows()
        .into_iter()
        .filter(|w| w.pid == pid && w.is_visible && w.frame.width >= 600.0 && w.frame.height >= 400.0)
        .map(|w| w.frame)
        .max_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)))
}

/// 窗口右边七成里接近曲线颜色的像素数。左边三成是导航，选中项旁也有同一种颜色的竖条。
fn line_pixels(shot: &Screenshot, frame: &ScreenRect) -> usize {
    let near = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() <= TOLERANCE;
    // 四周各让开几个像素：系统给活动窗口画的边框也可能是强调色。
    let columns = (frame.x + frame.width * 0.3) as i32..(frame.max_x() - 12.0) as i32;
    ((frame.y + 40.0) as i32..(frame.max_y() - 12.0) as i32)
        .flat_map(|y| columns.clone().map(move |x| (x, y)))
        .filter_map(|(x, y)| shot.pixel(x, y))
        .filter(|&(r, g, b)| {
            LINE_COLORS
                .iter()
                .any(|&(wr, wg, wb)| near(r, wr) && near(g, wg) && near(b, wb))
        })
        .count()
}
