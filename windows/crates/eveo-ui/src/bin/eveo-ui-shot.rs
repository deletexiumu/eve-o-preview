// SPDX-License-Identifier: GPL-3.0-or-later
//
// 界面截图工具：把设置窗口按明暗两套、首屏与整页两种高度画成 PNG。
// 另画预警浮窗、翻译浮窗底部回复翻译的几种状态（overlay-reply-*.png）与问题报告窗口。
// 用法：eveo-ui-shot --out <目录> [--scale 1.5] [--font Inter] [--lang zh]
// --lang 是界面语言的代码（en、zh、ru、ja、ko、fr、de、es），默认 zh；文件名加上语言代码。

//! `eveo-ui-shot`。

use std::path::PathBuf;

use eveo_core::model::AppLanguage;
use eveo_core::support::StringEnum;
use eveo_ui::screenshot::{ReplySample, ShotOptions, settings_png};

/// 取命令行里某个选项的值。
fn option(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(out) = option(&args, "--out").map(PathBuf::from) else {
        eprintln!("用法：eveo-ui-shot --out <目录> [--scale 1.5] [--font Inter] [--lang zh]");
        std::process::exit(2);
    };
    // 默认 1.5 倍，对应常见的 150% 缩放，图片看得清楚。
    let scale = option(&args, "--scale")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.5);
    // Linux 上没有 Segoe UI，截图时传 --font Inter；中日韩文字由系统字体回退补上。
    let font = option(&args, "--font").unwrap_or_else(|| "Segoe UI Variable Text".into());
    let code = option(&args, "--lang").unwrap_or_else(|| "zh".into());
    let Some(language) = AppLanguage::from_raw(&code) else {
        eprintln!("不认识的语言代码 {code}");
        std::process::exit(2);
    };
    if let Err(error) = std::fs::create_dir_all(&out) {
        eprintln!("建不了 {}：{error}", out.display());
        std::process::exit(2);
    }
    // 预警浮窗（380×260，与默认尺寸相同），只出一张：浮窗本来就是暗色的，不分明暗。
    let overlay = ShotOptions {
        dark: true,
        size: (380, 260),
        scale,
        font: font.clone(),
        page: 0,
        language,
    };
    let name = format!("overlay-intel.{code}.png");
    match eveo_ui::screenshot::overlay_png(&overlay)
        .and_then(|png| std::fs::write(out.join(&name), png).map_err(|e| e.to_string()))
    {
        Ok(()) => println!("{}", out.join(&name).display()),
        Err(error) => {
            eprintln!("{name}：{error}");
            std::process::exit(1);
        }
    }
    // 翻译浮窗底部回复翻译的几种状态（回复翻译设计 7.2 节），尺寸与预警浮窗相同。
    for (sample, state) in ReplySample::ALL {
        let name = format!("overlay-reply-{state}.{code}.png");
        match eveo_ui::screenshot::reply_overlay_png(&overlay, sample)
            .and_then(|png| std::fs::write(out.join(&name), png).map_err(|e| e.to_string()))
        {
            Ok(()) => println!("{}", out.join(&name).display()),
            Err(error) => {
                eprintln!("{name}：{error}");
                std::process::exit(1);
            }
        }
    }
    // 问题报告窗口（崩溃情境），明暗各一张，另加完成页。
    for (name, dark, done) in [
        ("report-light.png", false, false),
        ("report-dark.png", true, false),
        ("report-done-light.png", false, true),
    ] {
        let options = ShotOptions {
            dark,
            size: (800, 560),
            scale,
            font: font.clone(),
            page: 0,
            language,
        };
        // 文件名加上语言代码，与浮窗的截图相同；尺寸是 report.slint 的首选尺寸。
        let name = name.replace(".png", &format!(".{code}.png"));
        // 写不出来时立即退出，不留下半套截图。
        match eveo_ui::screenshot::report_png(&options, done)
            .and_then(|png| std::fs::write(out.join(&name), png).map_err(|e| e.to_string()))
        {
            Ok(()) => println!("{}", out.join(&name).display()),
            Err(error) => {
                eprintln!("{name}：{error}");
                std::process::exit(1);
            }
        }
    }
    // 更新窗口：可用（明暗各一张）、下载中与安装中，核对没有按钮时的排版。
    // 安装中没有按钮行，最容易出现说明框被压扁或标题被挤到中间；下载中的进度条在暗色下最难看清，所以各留一张。
    // 窗口大小 640×540 与应用里 update.slint 的默认大小一致；文件名带语言代码，几种语言的图可以放在同一目录里。
    use eveo_ui::update::PhaseKind::{Available, Downloading, Installing};
    for (name, dark, phase) in [
        ("update-available-light.png", false, Available),
        ("update-available-dark.png", true, Available),
        ("update-downloading-dark.png", true, Downloading),
        ("update-installing-light.png", false, Installing),
    ] {
        let options = ShotOptions {
            dark,
            size: (640, 540),
            scale,
            font: font.clone(),
            page: 0,
            language,
        };
        let name = name.replace(".png", &format!(".{code}.png"));
        match eveo_ui::screenshot::update_png(&options, phase)
            .and_then(|png| std::fs::write(out.join(&name), png).map_err(|e| e.to_string()))
        {
            Ok(()) => println!("{}", out.join(&name).display()),
            Err(error) => {
                eprintln!("{name}：{error}");
                std::process::exit(1);
            }
        }
    }
    // 「预览与布局」页：首屏（窗口默认大小）与整页（内容全部展开）各一张，明暗两套；「客户端」页明暗各一张；「切换与热键」页整页一张、暗色首屏一张。
    let shots = [
        ("settings-previews-light.png", false, 1, (1040, 760)),
        ("settings-previews-dark.png", true, 1, (1040, 760)),
        ("settings-previews-light-full.png", false, 1, (1040, 1560)),
        ("settings-previews-dark-full.png", true, 1, (1040, 1560)),
        ("settings-clients-light.png", false, 0, (1040, 760)),
        ("settings-clients-dark.png", true, 0, (1040, 760)),
        ("settings-switching-light-full.png", false, 2, (1040, 1500)),
        ("settings-switching-dark.png", true, 2, (1040, 760)),
        ("settings-profiles-light.png", false, 6, (1040, 760)),
        ("settings-profiles-dark.png", true, 6, (1040, 760)),
        ("settings-alerts-light-full.png", false, 3, (1040, 1700)),
        ("settings-alerts-dark.png", true, 3, (1040, 760)),
        ("settings-intel-light-full.png", false, 4, (1040, 1800)),
        ("settings-intel-dark.png", true, 4, (1040, 760)),
        ("settings-translation-light-full.png", false, 5, (1040, 1700)),
        ("settings-translation-dark.png", true, 5, (1040, 760)),
        ("settings-general-light-full.png", false, 7, (1040, 1080)),
        ("settings-general-dark.png", true, 7, (1040, 760)),
        ("settings-load-light-full.png", false, 10, (1040, 1300)),
        ("settings-load-dark.png", true, 10, (1040, 760)),
        ("settings-overview-light-full.png", false, 11, (1040, 1500)),
        ("settings-overview-dark.png", true, 11, (1040, 760)),
        ("settings-environment-light.png", false, 9, (1040, 900)),
        ("settings-environment-dark.png", true, 9, (1040, 760)),
        ("settings-about-light.png", false, 8, (1040, 900)),
        ("settings-about-dark.png", true, 8, (1040, 760)),
    ];
    // 逐张渲染；任何一张失败就以非零码退出，CI 能发现。
    for (name, dark, page, size) in shots {
        let options = ShotOptions {
            dark,
            size,
            scale,
            font: font.clone(),
            page,
            language,
        };
        // 文件名加上语言代码：settings-general-light.png → settings-general-light.zh.png。
        let name = name.replace(".png", &format!(".{code}.png"));
        match settings_png(&options)
            .and_then(|png| std::fs::write(out.join(&name), png).map_err(|e| e.to_string()))
        {
            Ok(()) => println!("{}", out.join(&name).display()),
            Err(error) => {
                eprintln!("{name}：{error}");
                std::process::exit(1);
            }
        }
    }
}
