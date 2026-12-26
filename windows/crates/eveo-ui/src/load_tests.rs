// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「帧率与负载」页的用例：限帧一组的读写与状态、曲线的路径与时段、数值的写法、对比的行。

use slint::Model;

use super::*;

/// 每秒一个点：CPU 依次是给出的值，GPU 是它的一半；`limited` 给出哪几秒限帧生效。
fn points(cpu: &[f64], limited: std::ops::Range<usize>) -> Vec<LoadPoint> {
    cpu.iter()
        .enumerate()
        .map(|(second, &cpu)| LoadPoint {
            at: second as f64,
            cpu,
            gpu: Some(cpu / 2.0),
            limited: limited.contains(&second),
        })
        .collect()
}

/// 页面内容，由 bind 的 Slint 用例调用（一个进程里只能有一套 Slint 平台，用例都在那里跑）。
pub(crate) fn check_page(ui: &SettingsWindow) {
    let model = ui.global::<LoadModel>();
    // 限帧：没设置过时读回仍是 None；打开开关、改帧数后写进配置。
    let mut general = GeneralSettings::default();
    show_frame_cap(ui, &general);
    read_frame_cap(ui, &mut general);
    assert_eq!(general.frame_cap, None);
    assert!(!model.get_frame_cap_enabled());
    assert_eq!(model.get_frame_cap_fps(), 60);
    model.set_frame_cap_enabled(true);
    model.set_frame_cap_fps(75);
    read_frame_cap(ui, &mut general);
    let expected = FrameCapSettings {
        enabled: true,
        fps: 75,
    };
    assert_eq!(general.frame_cap, Some(expected));

    // 状态：不支持时开关不能拨；AMD 时有红字警告与「尚未实测」脚注，NVIDIA 没有。
    let en = AppLanguage::En;
    show_frame_cap_status(ui, FrameCapStatus::Unsupported, None, en);
    assert!(!model.get_frame_cap_available());
    assert!(model.get_frame_cap_warning().is_empty());
    show_frame_cap_status(ui, FrameCapStatus::Applied(75), Some(Vendor::Amd), en);
    assert!(model.get_frame_cap_available());
    assert!(!model.get_frame_cap_warning().is_empty());
    assert!(model.get_frame_cap_untested());
    assert!(model.get_frame_cap_note().contains("75"));
    show_frame_cap_status(ui, FrameCapStatus::Applied(75), Some(Vendor::Nvidia), en);
    assert!(model.get_frame_cap_warning().is_empty());
    assert!(!model.get_frame_cap_untested());

    // 实时负载：没有客户端时只有说明；有样本后路径随宽高算出。
    show_live(ui, &[], &BTreeMap::new(), &[], en);
    assert!(!model.get_has_clients() && !model.get_has_samples());
    assert_eq!(model.get_rows().row_count(), 0);
    let revision = model.get_revision();
    show_live(ui, &[], &BTreeMap::new(), &points(&[10.0, 20.0], 0..0), en);
    assert_eq!(model.get_revision(), revision + 1);
    assert!(model.invoke_line(0, 0, 240.0, 100.0).starts_with('M'));
    assert_eq!(model.invoke_value_at(0, 0, 1.0), "20%");
    assert_eq!(model.invoke_line(9, 0, 240.0, 100.0), "");

    // 对比：进行中显示阶段，结束后每个客户端 CPU、GPU 各一行，合计在前。
    let running = CompareState {
        progress: Some((Phase::Before, 0.25)),
        ..CompareState::default()
    };
    show_comparison(ui, &running, &[], en);
    assert!(model.get_comparing() && !model.get_compare_phase().is_empty());
    let pair = |after| Pair {
        before: sample(100.0),
        after: sample(after),
    };
    let outcome = Outcome {
        clients: [(7, pair(40.0))].into(),
        total: pair(40.0),
    };
    let done = CompareState {
        outcome: Some(&outcome),
        ..CompareState::default()
    };
    show_comparison(ui, &done, &[], en);
    let rows: Vec<OutcomeRow> = model.get_outcome().iter().collect();
    assert_eq!(rows.len(), 4);
    assert!(rows[0].strong && rows[0].change == "−60%");
    assert_eq!(rows[2].name, "PID 7");
    assert!(!model.get_comparing() && !model.get_outcome_unchanged());
    let flat = Outcome {
        clients: BTreeMap::new(),
        total: pair(98.0),
    };
    assert!(is_unchanged(&flat));
}

/// 一个样本，GPU 是 CPU 的一半。
fn sample(cpu: f64) -> LoadSample {
    LoadSample {
        cpu,
        gpu: Some(cpu / 2.0),
        memory_bytes: 0,
    }
}

/// 路径：最后一个点在右端；读不到的点处断开；上限取整到刻度。
#[test]
fn line_breaks_at_missing_points() {
    let mut list = points(&[50.0, 100.0, 0.0], 0..0);
    // 最高 100，留 5% 后上限是 200。
    let line = line_commands(Chart::Cpu, &list, 120.0, 102.0);
    assert_eq!(line, "M118.0 76.0 L119.0 51.0 L120.0 101.0 ");
    list[1].gpu = None;
    let line = line_commands(Chart::Gpu, &list, 120.0, 102.0);
    assert_eq!(line.matches('M').count(), 2);
    assert_eq!(line_commands(Chart::Cpu, &[], 120.0, 102.0), "");
}

/// 时段：相接的合并，中间断开的分成两段。
#[test]
fn limited_spans_merge() {
    let mut list = points(&[1.0; 6], 1..3);
    list[5].limited = true;
    let spans = limited_spans(&list);
    assert_eq!(spans.len(), 2);
    let at = |second: f64| position(second, 5.0) as f32;
    assert_eq!(spans[0], (at(0.0), at(2.0)));
    assert_eq!(spans[1], (at(4.0), at(5.0)));
}

/// 数值的写法。
#[test]
fn formats() {
    assert_eq!(percent(Some(0.56)), "0.6%");
    assert_eq!(percent(Some(49.4)), "49%");
    assert_eq!(percent(None), "—");
    assert_eq!(memory(Some(2_684_354_560)), "2.5 GB");
    assert_eq!(change_text(Some(-0.684)), "−68%");
    assert_eq!(change_text(Some(0.12)), "+12%");
    assert_eq!(change_text(Some(0.001)), "0%");
    assert_eq!(change_text(None), "—");
}
