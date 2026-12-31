// SPDX-License-Identifier: GPL-3.0-or-later
//
// 配置文件位置与外部改动的端到端检查（docs/design-config-location.md）：把 exe 复制到单独的文件夹，
// 旁边放上便携标记与配置，启动后靠缩略图的位置判断应用用的是哪份配置：
// - 用 exe 旁边的配置，不在 %APPDATA% 里另建一份；
// - 运行中从外面改了文件（带 BOM、压成一行，像旧版记事本存的）：缩略图跟着移动，文件不被写回；
// - 改坏了文件：缩略图不动、文件不动；改好后又跟着移动。
// 迁移的按钮要点设置窗口，不在这里测；迁移的规则由 eveo_app_core::config_session 的单元测试覆盖。

//! `eveo-probe ci --app` 的配置文件检查。

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use eveo_core::geometry::ScreenRect;
use eveo_platform_win::message_loop::pump_for;
use serde_json::{Value, json};

use super::Report;
use super::app::{frame_for, park_cursor, thumbnail_frames, wait_for};

/// 看哪个角色的缩略图。
const PILOT: &str = "Test Pilot 1";
/// 等缩略图到位的上限：后台线程每秒看一次，要连续两次相同。
const TIMEOUT: Duration = Duration::from_secs(10);

/// 跑一遍。`base` 是冒烟检查里应用自己写出的配置。
pub(super) fn check(app: &Path, base: &Value, out: &Path, report: &mut Report) {
    if let Err(error) = run(app, base, out, report) {
        report.check(
            "配置文件：检查能运行",
            false,
            true,
            json!({"error": error.to_string()}),
        );
    }
}

/// 准备文件夹、启动应用、逐项核对，最后总会结束应用。
fn run(app: &Path, base: &Value, out: &Path, report: &mut Report) -> std::io::Result<()> {
    let root = out.join("portable");
    let _ = std::fs::remove_dir_all(&root);
    let (folder, data) = (root.join("app"), root.join("appdata"));
    std::fs::create_dir_all(&folder)?;
    std::fs::create_dir_all(&data)?;
    let exe = folder.join("eve-o-preview.exe");
    std::fs::copy(app, &exe)?;
    // 标记只看在不在，内容随意。
    std::fs::write(folder.join("eveo-portable.txt"), "probe")?;
    let config = folder.join("config.json");
    std::fs::write(&config, moved(base, 60.0).to_string())?;
    park_cursor();
    let mut child = Command::new(&exe)
        .arg("--background")
        .env("APPDATA", &data)
        .env("LOCALAPPDATA", root.join("local"))
        .spawn()?;
    let result = observe(child.id(), base, &config, &data, report);
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// 应用运行期间的核对。
fn observe(pid: u32, base: &Value, config: &Path, data: &Path, report: &mut Report) -> std::io::Result<()> {
    let first = placed(pid, &moved(base, 60.0));
    let elsewhere = data.join("EVE-O Preview").join("config.json");
    report.check(
        "配置文件：用 exe 旁边的那份，不在默认位置另建",
        first.is_some() && !elsewhere.exists(),
        true,
        json!({"placed": first.is_some(), "defaultExists": elsewhere.exists()}),
    );

    // 像旧版记事本那样存：开头有 BOM；压成一行，与应用自己的排版不同，写回了就看得出来。
    let edited = with_bom(&moved(base, 260.0));
    std::fs::write(config, &edited)?;
    let second = placed(pid, &moved(base, 260.0));
    // 多等 2 秒，让可能的写回（延迟 0.5 秒）发生。
    pump_for(Duration::from_secs(2));
    let untouched = std::fs::read(config)? == edited;
    report.check(
        "配置文件：外部改动自动生效且不写回",
        second.is_some() && untouched,
        true,
        json!({"placed": second.is_some(), "untouched": untouched}),
    );

    // 改坏：去掉最后一个花括号。应用应留在原来的设置上，也不动这个文件。
    let broken = &edited[..edited.len() - 1];
    std::fs::write(config, broken)?;
    pump_for(Duration::from_secs(4));
    let still = placed(pid, &moved(base, 260.0)).is_some();
    let kept = std::fs::read(config)? == broken;
    std::fs::write(config, moved(base, 460.0).to_string())?;
    let third = placed(pid, &moved(base, 460.0));
    report.check(
        "配置文件：改坏时保持原样，改好后自动读入",
        still && kept && third.is_some(),
        true,
        json!({"still": still, "kept": kept, "recovered": third.is_some()}),
    );
    Ok(())
}

/// 等角色的缩略图出现在配置写的位置上。
fn placed(pid: u32, config: &Value) -> Option<ScreenRect> {
    wait_for(TIMEOUT, || frame_for(config, &thumbnail_frames(pid), PILOT))
}

/// 在应用写出的配置上改角色缩略图的横坐标。
fn moved(base: &Value, x: f64) -> Value {
    let mut config = base.clone();
    let active = config["activeProfileID"].clone();
    let profiles = config["profiles"].as_array_mut().into_iter().flatten();
    for profile in profiles.filter(|p| p["id"] == active) {
        let layout = &mut profile["layouts"][PILOT];
        layout["x"] = json!(x);
        layout["y"] = json!(420.0);
    }
    config
}

/// 开头加上 UTF-8 的 BOM。
fn with_bom(config: &Value) -> Vec<u8> {
    let mut bytes = b"\xEF\xBB\xBF".to_vec();
    bytes.extend_from_slice(config.to_string().as_bytes());
    bytes
}
