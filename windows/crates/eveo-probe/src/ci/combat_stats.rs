// SPDX-License-Identifier: GPL-3.0-or-later
//
// 战斗统计的端到端检查（docs/design-combat-stats.md）：用写好的配置启动真正的 eve-o-preview.exe，
// 往临时目录里的假游戏日志追加战斗行，再从屏幕截图里核对统计真的画在了对应角色的缩略图上。
// - 配置与日志都在探针输出目录下，不碰运行机器上的真实配置与 EVE 日志；
// - 两轮：中文、默认尺寸与字号；德文、较小的尺寸与最大字号（标签最长，要换短标签或缩小）；
// - 每个角色的日志内容不同，看的是与客户端底色差别大的那种文字颜色，画错窗口也查得出来；
// - 停止写日志后，过了统计时长数字应消失；
// - 每轮存一张截图（combat-stats-*.bmp），描边、图标与排版由人看。

//! `eveo-probe ci --app` 的战斗统计检查。

use std::io::Write;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eveo_core::combat_log::present::{INCOMING_COLOR, OUTGOING_COLOR, SHIELD_COLOR};
use eveo_core::geometry::ScreenRect;
use eveo_core::logging::format::utc_timestamp;
use eveo_platform_win::message_loop::pump_for;
use eveo_platform_win::screenshot::Screenshot;
use serde_json::{Value, json};

use super::Report;
use super::app::{frame_for, park_cursor, read_json, thumbnail_frames, wait_for};

/// 统计时长（秒）：取允许的最小值，等数字消失时不用等太久。
const WINDOW_SECONDS: u32 = 5;
/// 一个角色的缩略图上，某种颜色至少要有这么多像素才算画出了文字；没有统计时是 0。
/// 小字号的笔画大多是抗锯齿的混合色：11 号字的一个图标加三位数，接近本色的只有 15～25 个像素。
const MINIMUM_PIXELS: usize = 8;
/// 取色的容差（每个通道）：文字边缘有抗锯齿，只数笔画中间接近本色的像素。
const TOLERANCE: i32 = 28;

/// 一轮检查的设定。
struct Round {
    /// 截图文件名与报告里的名字。
    name: &'static str,
    /// 界面语言（`EVEO_LANG`）。
    language: &'static str,
    /// 缩略图尺寸。
    size: (u32, u32),
    /// 统计的文字大小。
    font_size: u32,
}

/// 两轮：平常的样子，与最挤的样子。
const ROUNDS: [Round; 2] = [
    Round {
        name: "zh-384x216-11",
        language: "zh",
        size: (384, 216),
        font_size: 11,
    },
    Round {
        name: "de-192x108-18",
        language: "de",
        size: (192, 108),
        font_size: 18,
    },
];

/// 每个角色写哪些战斗行（时间戳之后的部分），以及要在它的缩略图上找到的文字颜色。
/// 顺序与 `FAKES` 的前三个相同：客户端底色依次是红、绿、蓝，所以分别找绿、蓝、红色的字。
const PILOTS: [(&str, &str, &[&str]); 3] = [
    (
        "Test Pilot 1",
        OUTGOING_COLOR,
        &[
            "<color=0xff00ffff><b>448</b> <color=0x77ffffff><font size=10>to</font> <b><color=0xffffffff>Sample Target</b><font size=10><color=0x77ffffff> - Mega Pulse Laser II - Hits",
            "<color=0xffcc0000><b>241</b> <color=0x77ffffff><font size=10>from</font> <b><color=0xffffffff>Sample Pilot</b><font size=10><color=0x77ffffff> - Large EMP Smartbomb II - Hits",
        ],
    ),
    (
        "Test Pilot 2",
        SHIELD_COLOR,
        &[
            "<color=0xff00ffff><b>1300</b> <color=0x77ffffff><font size=10>to</font> <b><color=0xffffffff>Sample Target</b><font size=10><color=0x77ffffff> - Scourge Fury Heavy Missile - Hits",
            "<color=0xffccff66><b>103</b><color=0x77ffffff><font size=10>远程护盾回充增量由</font><b><color=0xffffffff>Sample Pilot</b><font size=10> - 小型远程维修器*</font>",
            "<color=0xffccff66><b>112</b><color=0x77ffffff><font size=10>远程装甲维修量至</font><b><color=0xffffffff>Sample Pilot</b><font size=10> - 小型远程维修器*</font>",
        ],
    ),
    (
        "Test Pilot 3",
        INCOMING_COLOR,
        &[
            "<color=0xff00ffff><b>86</b> <color=0x77ffffff><font size=10>to</font> <b><color=0xffffffff>Sample Target</b><font size=10><color=0x77ffffff> - Warrior II - Hits",
            "<color=0xffcc0000><b>532</b> <color=0x77ffffff><font size=10>from</font> <b><color=0xffffffff>Sample Pilot</b><font size=10><color=0x77ffffff> - Neutron Blaster Cannon II - Hits",
        ],
    ),
];

/// 依次跑两轮。`base` 是冒烟检查里应用自己写出的配置，在它上面改，不必手写完整配置。
pub(super) fn check(app: &Path, base: &Value, out: &Path, report: &mut Report) {
    for (index, round) in ROUNDS.iter().enumerate() {
        // 每轮用新的目录：上一轮的应用是强制结束的，留下的会话标记会被当成异常退出。
        let data = out.join(format!("appdata-stats-{index}"));
        let result = check_round(app, base, out, &data, round, report);
        if let Err(error) = result {
            let detail = json!({"error": error.to_string()});
            report.check(&format!("战斗统计（{}）能运行", round.name), false, true, detail);
        }
    }
}

/// 跑一轮：写配置与日志文件、启动应用、边写日志边截图核对。应用总会被结束。
fn check_round(
    app: &Path,
    base: &Value,
    out: &Path,
    data: &Path,
    round: &Round,
    report: &mut Report,
) -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(data);
    let logs = std::path::absolute(data.join("logs"))?;
    std::fs::create_dir_all(logs.join("Gamelogs"))?;
    std::fs::create_dir_all(data.join("EVE-O Preview"))?;
    let config_path = data.join("EVE-O Preview").join("config.json");
    std::fs::write(&config_path, config(base, round, &logs).to_string())?;
    for (name, _, _) in PILOTS {
        std::fs::write(log_path(&logs, name), header(name))?;
    }
    park_cursor();
    let mut child: Child = Command::new(app)
        .arg("--background")
        .env("APPDATA", data)
        .env("LOCALAPPDATA", data.join("local"))
        .env("EVEO_LANG", round.language)
        .spawn()?;
    observe(child.id(), &config_path, &logs, out, round, report);
    let _ = child.kill();
    let _ = child.wait();
    Ok(())
}

/// 应用运行期间的核对：统计出现在每个角色的缩略图上，停写日志后消失。
fn observe(pid: u32, config_path: &Path, logs: &Path, out: &Path, round: &Round, report: &mut Report) {
    let frames = wait_for(Duration::from_secs(15), || {
        let config = read_json(config_path)?;
        let frames = thumbnail_frames(pid);
        PILOTS
            .iter()
            .map(|(name, _, _)| frame_for(&config, &frames, name))
            .collect::<Option<Vec<_>>>()
    });
    let Some(frames) = frames else {
        let name = format!("战斗统计（{}）：缩略图按配置的位置出现", round.name);
        report.check(&name, false, true, json!({"found": thumbnail_frames(pid).len()}));
        return;
    };

    // 每秒每个角色各追加一次，直到三个缩略图上都看得到要找的颜色；应用接上日志文件需要一点时间。
    let mut counts = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    let shown = loop {
        append_lines(logs);
        pump_for(Duration::from_secs(1));
        if let Ok(shot) = Screenshot::capture() {
            counts = count_all(&shot, &frames);
            if counts.iter().all(|&count| count >= MINIMUM_PIXELS) {
                // 再写几秒，让 DPS 累积成平常的样子后再存图。
                for _ in 0..3 {
                    append_lines(logs);
                    pump_for(Duration::from_secs(1));
                }
                break true;
            }
        }
        if Instant::now() >= deadline {
            break false;
        }
    };
    let file = out.join(format!("combat-stats-{}.bmp", round.name));
    let saved = Screenshot::capture().is_ok_and(|shot| shot.write_bmp(&file).is_ok());
    report.check(
        &format!("战斗统计（{}）画在各自角色的缩略图上（截图取色）", round.name),
        shown,
        true,
        json!({"pixels": counts, "minimum": MINIMUM_PIXELS, "screenshot": saved}),
    );

    // 不再写日志：统计时长过后全部消失。多给几秒，容下每秒一次的刷新。
    let gone = wait_for(Duration::from_secs(u64::from(WINDOW_SECONDS) + 6), || {
        let counts = count_all(&Screenshot::capture().ok()?, &frames);
        counts.iter().all(|&count| count < MINIMUM_PIXELS).then_some(())
    });
    report.check(
        &format!("战斗统计（{}）在没有新记录后消失", round.name),
        shown && gone.is_some(),
        true,
        json!({}),
    );
}

/// 在应用写出的配置上改：打开统计与全部项目、指定日志目录、缩略图不透明，并把三个角色的缩略图排开。
fn config(base: &Value, round: &Round, logs: &Path) -> Value {
    let mut config = base.clone();
    config["general"]["eveLogDirectory"] = json!(logs.display().to_string());
    let active = config["activeProfileID"].clone();
    let profiles = config["profiles"].as_array_mut().into_iter().flatten();
    for profile in profiles.filter(|p| p["id"] == active) {
        profile["combatStats"] = json!({
            "enabled": true, "showDPS": true, "showSingleHit": true, "showWeaponIcon": true,
            "showRepairs": true, "windowSeconds": WINDOW_SECONDS, "fontSize": round.font_size,
        });
        // 文字颜色按截图核对，不能让缩略图后面的内容透上来。
        profile["thumbnail"]["opacity"] = json!(1.0);
        // 登录界面的缩略图默认在 (5, 40)，会与下面排开的重叠，谁在上面不固定；挪到右边去。
        profile["loginPosition"] = json!({"x": 20 + round.size.0 + 40, "y": 20});
        for (index, (name, _, _)) in PILOTS.iter().enumerate() {
            // 竖着排，假客户端窗口也在主屏左上，缩略图总在最前，不会被挡住。
            let layout = &mut profile["layouts"][*name];
            layout["x"] = json!(20);
            layout["y"] = json!(20 + index as u32 * (round.size.1 + 20));
            layout["width"] = json!(round.size.0);
            layout["height"] = json!(round.size.1);
        }
    }
    config
}

/// 某个角色的假日志文件。
fn log_path(logs: &Path, name: &str) -> std::path::PathBuf {
    let digit = name.chars().last().unwrap_or('0');
    logs.join("Gamelogs").join(format!("20260101_000000_{digit}.txt"))
}

/// 日志文件头，写明收听的角色。
fn header(name: &str) -> String {
    let line = "-".repeat(60);
    format!("{line}\n  Game Log\n  Listener: {name}\n  Session Started: 2026.01.01 00:00:00\n{line}\n")
}

/// 给每个角色的日志追加一组战斗行，时间取现在（EVE 日志用 UTC）。写不了时这一次作罢，由像素检查报错。
fn append_lines(logs: &Path) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    // 2026-01-01T00:00:10.000Z → 2026.01.01 00:00:10
    let stamp = utc_timestamp(now)[..19].replace('-', ".").replace('T', " ");
    for (name, _, lines) in PILOTS {
        let text: String = lines
            .iter()
            .map(|line| format!("[ {stamp} ] (combat) {line}\n"))
            .collect();
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(log_path(logs, name));
        let _ = file.and_then(|mut file| file.write_all(text.as_bytes()));
    }
}

/// 每个角色的缩略图上，要找的那种文字颜色各有多少像素。
fn count_all(shot: &Screenshot, frames: &[ScreenRect]) -> Vec<usize> {
    PILOTS
        .iter()
        .zip(frames)
        .map(|((_, color, _), frame)| count(shot, frame, color))
        .collect()
}

/// 矩形内接近某种颜色（`#RRGGBB`）的像素数。
fn count(shot: &Screenshot, frame: &ScreenRect, color: &str) -> usize {
    let wanted = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0);
    let near =
        |value: u8, shift: u32| (i32::from(value) - ((wanted >> shift) & 0xFF) as i32).abs() <= TOLERANCE;
    let columns = frame.x.ceil() as i32..frame.max_x() as i32;
    (frame.y.ceil() as i32..frame.max_y() as i32)
        .flat_map(|y| columns.clone().map(move |x| (x, y)))
        .filter_map(|(x, y)| shot.pixel(x, y))
        .filter(|&(r, g, b)| near(r, 16) && near(g, 8) && near(b, 0))
        .count()
}
