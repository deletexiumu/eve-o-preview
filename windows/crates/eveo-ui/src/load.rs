// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「帧率与负载」页的绑定（docs/design-fps-limit.md 第 6 节），对应 macOS 的 LoadPage 与 LoadChart：
// - 限帧一组的开关与帧数在配置的 general.frameCap，状态与说明按 FrameCapStatus 与显卡厂商拼出；
// - 曲线：Slint 没有图表控件，这里把历史换成 Path 的命令。图的宽高只有界面知道，所以路径由回调按宽高算出；
// - 数值的写法与 macOS 相同：占用不到 10% 时保留一位小数，读不到时写「—」。

//! 「帧率与负载」页。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::rc::Rc;

use eveo_core::clients::title::display_title;
use eveo_core::frame_cap::{FrameCapSettings, FrameCapStatus, Vendor};
use eveo_core::load::{AbortReason, HISTORY_SPAN, LoadPoint, LoadSample, Outcome, Pair, Phase, change};
use eveo_core::model::{AppLanguage, EveClient, GeneralSettings, Pid};
use eveo_l10n::SettingsStrings;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::{ChartData, LimitedSpan, LoadModel, LoadRow, OutcomeRow, SettingsWindow};

/// 读不到时的占位。
const MISSING: &str = "—";
/// 对比前后的变化小于这个比例时，提示「几乎没有变化」。
const NOTICEABLE_CHANGE: f64 = 0.05;

// MARK: - 限帧一组

/// 把 general.frameCap 显示到页上；没有设置过时按默认值显示（关闭、60 帧）。
pub fn show_frame_cap(ui: &SettingsWindow, general: &GeneralSettings) {
    let model = ui.global::<LoadModel>();
    let frame_cap = general.frame_cap.clone().unwrap_or_default();
    model.set_frame_cap_enabled(frame_cap.enabled);
    model.set_frame_cap_fps(i32::try_from(frame_cap.fps).unwrap_or(60));
}

/// 从页上读回 general.frameCap。
/// 页上的值与默认值相同且配置里本来没有这个键时保持 `None`，不往配置文件里多写一个键。
pub fn read_frame_cap(ui: &SettingsWindow, general: &mut GeneralSettings) {
    let model = ui.global::<LoadModel>();
    let frame_cap = FrameCapSettings {
        enabled: model.get_frame_cap_enabled(),
        fps: i64::from(model.get_frame_cap_fps()),
    };
    if general.frame_cap.is_some() || frame_cap != FrameCapSettings::default() {
        general.frame_cap = Some(frame_cap);
    }
}

/// 限帧一组的状态：能不能拨开关、开关下方的说明、AMD 的红字警告，以及 AMD、Intel 的「尚未实测」脚注。
/// 说明按 [`FrameCapStatus`]、显卡厂商与界面语言拼出。
pub fn show_frame_cap_status(
    ui: &SettingsWindow,
    status: FrameCapStatus,
    vendor: Option<Vendor>,
    language: AppLanguage,
) {
    let view = frame_cap_view(eveo_l10n::settings(language), status, vendor);
    let model = ui.global::<LoadModel>();
    model.set_frame_cap_available(status.is_available());
    model.set_frame_cap_note(view.note.into());
    model.set_frame_cap_warning(view.warning.into());
    model.set_frame_cap_untested(view.untested);
}

/// 限帧一组要显示的文字。
#[derive(Debug, PartialEq, Eq)]
struct FrameCapView {
    /// 开关下方的说明。
    note: String,
    /// 红字警告（AMD 是全局限帧）；没有时为空串。
    warning: String,
    /// 是否显示「AMD、Intel 尚未实测」的脚注。
    untested: bool,
}

/// 按状态与厂商求出要显示的文字。没有限帧时显示这家的默认说明（做法与关闭时还原）。
fn frame_cap_view(
    text: &dyn SettingsStrings,
    status: FrameCapStatus,
    vendor: Option<Vendor>,
) -> FrameCapView {
    let name = match vendor {
        Some(Vendor::Nvidia) | None => "NVIDIA",
        Some(Vendor::Amd) => "AMD",
        Some(Vendor::Intel) => "Intel",
    };
    let note = match (status, vendor) {
        (FrameCapStatus::Checking, _) => text.frame_cap_checking().to_owned(),
        (FrameCapStatus::Unsupported, _) => text.frame_cap_unsupported().to_owned(),
        (FrameCapStatus::Ready, Some(Vendor::Amd)) => text.frame_cap_help_amd().to_owned(),
        (FrameCapStatus::Ready, Some(Vendor::Intel)) => text.frame_cap_help_intel().to_owned(),
        (FrameCapStatus::Ready, _) => text.frame_cap_help().to_owned(),
        (FrameCapStatus::Applied(fps), Some(Vendor::Amd)) => text.frame_cap_applied_amd(i64::from(fps)),
        (FrameCapStatus::Applied(fps), _) => text.frame_cap_applied(i64::from(fps), name),
        (FrameCapStatus::NeedsAdmin, _) => text.frame_cap_needs_admin(name),
        // 不知道是哪家（子进程异常结束）：不提厂商名。
        (FrameCapStatus::Failed(code), None) => text.frame_cap_failed_unknown(i64::from(code)),
        (FrameCapStatus::Failed(code), Some(_)) => text.frame_cap_failed(i64::from(code), name),
    };
    let amd = vendor == Some(Vendor::Amd);
    FrameCapView {
        note,
        warning: if amd {
            text.frame_cap_amd_warning().to_owned()
        } else {
            String::new()
        },
        // 检测失败但不知道厂商时也提示：没有 NVIDIA 才会走到 AMD、Intel 的检测。
        untested: amd
            || vendor == Some(Vendor::Intel)
            || matches!((status, vendor), (FrameCapStatus::Failed(_), None)),
    }
}

// MARK: - 实时负载

/// 显示实时负载：每个客户端一行、合计与两条曲线。没有客户端时只留一句说明。
pub fn show_live(
    ui: &SettingsWindow,
    clients: &[EveClient],
    samples: &BTreeMap<Pid, LoadSample>,
    points: &[LoadPoint],
    language: AppLanguage,
) {
    let model = ui.global::<LoadModel>();
    model.set_has_clients(!clients.is_empty());
    // 有历史就画图：某一秒没读到样本时曲线留着，不闪回「正在收集」。
    model.set_has_samples(!points.is_empty());
    let mut rows: Vec<LoadRow> = clients
        .iter()
        .map(|client| load_row(client_name(client), samples.get(&client.pid)))
        .collect();
    // 只有一个客户端时合计与它相同，不重复写。
    if clients.len() > 1 {
        let total = (!samples.is_empty()).then(|| LoadSample::total(samples.values()));
        rows.push(load_row(
            eveo_l10n::load(language).total().to_owned(),
            total.as_ref(),
        ));
    }
    model.set_rows(ModelRc::new(VecModel::from(rows)));
    // 两张图共用一份点：回调持有它，界面按宽高来要路径。
    // 每次刷新换一份新的，旧的随旧回调释放。
    let shared: Rc<[LoadPoint]> = points.into();
    let charts = [Chart::Cpu, Chart::Gpu];
    model.set_cpu(chart_data(Chart::Cpu, points));
    model.set_gpu(chart_data(Chart::Gpu, points));
    let spans: Vec<LimitedSpan> = limited_spans(points)
        .into_iter()
        .map(|(start, end)| LimitedSpan { start, end })
        .collect();
    model.set_limited(ModelRc::new(VecModel::from(spans)));
    // 第二个参数是修订号，只用来让界面重算，这里不用。
    let source = Rc::clone(&shared);
    model.on_line(move |index, _, width, height| {
        chart_at(&charts, index)
            .map(|chart| line_commands(chart, &source, width, height))
            .unwrap_or_default()
            .into()
    });
    model.on_value_at(move |index, _, fraction| {
        chart_at(&charts, index)
            .and_then(|chart| value_near(chart, &shared, fraction))
            .unwrap_or_default()
            .into()
    });
    model.set_revision(model.get_revision().wrapping_add(1));
}

/// 按下标取图；越界（不应出现）时为 `None`。
fn chart_at(charts: &[Chart], index: i32) -> Option<Chart> {
    usize::try_from(index).ok().and_then(|i| charts.get(i)).copied()
}

/// 客户端的名字，与「客户端」页、缩略图标题的写法相同。
fn client_name(client: &EveClient) -> String {
    display_title(&client.identity, client.pid)
}

/// 表格的一行；没有样本时各项写「—」。
fn load_row(name: String, sample: Option<&LoadSample>) -> LoadRow {
    LoadRow {
        name: name.into(),
        cpu: percent(sample.map(|s| s.cpu)).into(),
        gpu: percent(sample.and_then(|s| s.gpu)).into(),
        memory: memory(sample.map(|s| s.memory_bytes)).into(),
    }
}

/// 两张图各取哪一项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Chart {
    /// 全部客户端的 CPU 之和。
    Cpu,
    /// 全部客户端的 GPU 之和。
    Gpu,
}

impl Chart {
    /// 一个点在这张图上的值；读不到时为 `None`。
    fn value(self, point: &LoadPoint) -> Option<f64> {
        match self {
            Chart::Cpu => Some(point.cpu),
            Chart::Gpu => point.gpu,
        }
    }

    /// 纵轴的上限：取整到好读的刻度，至少 20%，免得很低的占用被画成大起大落。
    fn ceiling(self, points: &[LoadPoint]) -> f64 {
        /// 可选的上限。
        const STEPS: [f64; 12] = [
            20.0, 40.0, 60.0, 100.0, 200.0, 300.0, 400.0, 600.0, 800.0, 1000.0, 1600.0, 2400.0,
        ];
        let highest = points.iter().filter_map(|p| self.value(p)).fold(0.0, f64::max);
        // 顶上留 5%，线不贴着上沿。
        STEPS
            .into_iter()
            .find(|&step| step >= highest * 1.05)
            .unwrap_or_else(|| (highest / 1000.0).ceil() * 1000.0)
    }
}

/// 一张图的当前值与刻度。
fn chart_data(chart: Chart, points: &[LoadPoint]) -> ChartData {
    let top = chart.ceiling(points);
    ChartData {
        current: percent(points.last().and_then(|p| chart.value(p))).into(),
        top: format!("{top:.0}%").into(),
        middle: format!("{:.0}%", top / 2.0).into(),
    }
}

/// 一个时刻在横轴上的比例：左端是两分钟前，右端是最后一个点。
fn position(at: f64, latest: f64) -> f64 {
    ((at - latest) / HISTORY_SPAN + 1.0).clamp(0.0, 1.0)
}

/// 曲线的路径命令，单位是逻辑像素。读不到的点处断开。
fn line_commands(chart: Chart, points: &[LoadPoint], width: f32, height: f32) -> String {
    let Some(latest) = points.last().map(|p| p.at) else {
        return String::new();
    };
    let ceiling = chart.ceiling(points);
    let mut commands = String::new();
    let mut connected = false;
    for point in points {
        let Some(value) = chart.value(point) else {
            connected = false;
            continue;
        };
        let x = position(point.at, latest) * f64::from(width);
        // 上下各留 1 像素，2 像素粗的线不会被裁掉一半。
        let y = 1.0 + (1.0 - value / ceiling) * (f64::from(height) - 2.0);
        let command = if connected { 'L' } else { 'M' };
        connected = true;
        // 写进 String 不会失败。
        let _ = write!(commands, "{command}{x:.1} {y:.1} ");
    }
    commands
}

/// 离横坐标最近的点的值。
fn value_near(chart: Chart, points: &[LoadPoint], fraction: f32) -> Option<String> {
    let latest = points.last()?.at;
    let distance = |p: &LoadPoint| (position(p.at, latest) - f64::from(fraction)).abs();
    let nearest = points.iter().min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
    Some(percent(chart.value(nearest)))
}

/// 限帧生效的时段，换成横轴上的比例；相接的合并，底色才不会有接缝。每个点代表它之前的那一段。
fn limited_spans(points: &[LoadPoint]) -> Vec<(f32, f32)> {
    let Some(latest) = points.last().map(|p| p.at) else {
        return Vec::new();
    };
    let mut spans: Vec<(f32, f32)> = Vec::new();
    let mut previous: Option<f64> = None;
    for point in points {
        // 第一个点之前没有数据，按采样间隔往前一秒画起。
        let start = position(previous.unwrap_or(point.at - 1.0), latest) as f32;
        let end = position(point.at, latest) as f32;
        previous = Some(point.at);
        if !point.limited {
            continue;
        }
        match spans.last_mut() {
            Some(last) if start <= last.1 => last.1 = end,
            _ => spans.push((start, end)),
        }
    }
    spans
}

// MARK: - 对比

/// 对比的现状。
#[derive(Debug, Clone, Copy, Default)]
pub struct CompareState<'a> {
    /// 进行中的阶段与完成的比例。
    pub progress: Option<(Phase, f64)>,
    /// 上次中止的原因。
    pub abort: Option<AbortReason>,
    /// 上次的结果。
    pub outcome: Option<&'a Outcome>,
}

/// 显示对比的进度、中止原因或结果。
pub fn show_comparison(
    ui: &SettingsWindow,
    state: &CompareState<'_>,
    clients: &[EveClient],
    language: AppLanguage,
) {
    let text = eveo_l10n::load(language);
    let model = ui.global::<LoadModel>();
    model.set_comparing(state.progress.is_some());
    if let Some((phase, fraction)) = state.progress {
        model.set_compare_fraction(fraction as f32);
        let phase = match phase {
            Phase::SettleBefore => text.phase_settle_before(),
            Phase::Before => text.phase_before(),
            Phase::SettleAfter => text.phase_settle_after(),
            Phase::After => text.phase_after(),
        };
        model.set_compare_phase(phase.into());
    }
    let abort = match state.abort {
        None => "",
        Some(AbortReason::Cancelled) => text.abort_cancelled(),
        Some(AbortReason::ClientsChanged) => text.abort_clients_changed(),
        Some(AbortReason::ActiveChanged) => text.abort_active_changed(),
        Some(AbortReason::NotApplied) => text.abort_not_applied(),
    };
    model.set_compare_abort(abort.into());
    let mut rows = Vec::new();
    if let Some(outcome) = state.outcome {
        push_pair(&mut rows, text.total().to_owned(), &outcome.total, true);
        for (&pid, pair) in &outcome.clients {
            // 测完后退出的客户端只显示 PID。
            let name = clients
                .iter()
                .find(|c| c.pid == pid)
                .map_or_else(|| format!("PID {pid}"), client_name);
            push_pair(&mut rows, name, pair, false);
        }
    }
    model.set_outcome(ModelRc::new(VecModel::from(rows)));
    model.set_outcome_unchanged(state.outcome.is_some_and(is_unchanged));
}

/// 合计的 CPU 与 GPU 都没有明显变化。
fn is_unchanged(outcome: &Outcome) -> bool {
    let total = &outcome.total;
    // 算不出变化率（占用太低或读不到）时按没有变化处理。
    let small = |before, after| change(before, after).is_none_or(|c| c.abs() < NOTICEABLE_CHANGE);
    small(Some(total.before.cpu), Some(total.after.cpu)) && small(total.before.gpu, total.after.gpu)
}

/// 一个客户端的两行：CPU、GPU（前后都读不到时不写）。
fn push_pair(rows: &mut Vec<OutcomeRow>, name: String, pair: &Pair, strong: bool) {
    let row = |name: String, item: &str, before: Option<f64>, after: Option<f64>| OutcomeRow {
        name: name.into(),
        item: item.into(),
        before: percent(before).into(),
        after: percent(after).into(),
        change: change_text(change(before, after)).into(),
        strong,
    };
    rows.push(row(name, "CPU", Some(pair.before.cpu), Some(pair.after.cpu)));
    if pair.before.gpu.is_some() || pair.after.gpu.is_some() {
        rows.push(row(String::new(), "GPU", pair.before.gpu, pair.after.gpu));
    }
}

// MARK: - 数值的写法

/// 占用的百分比：不到 10 时保留一位小数。
fn percent(value: Option<f64>) -> String {
    match value {
        None => MISSING.to_owned(),
        Some(value) if value < 9.95 => format!("{value:.1}%"),
        Some(value) => format!("{value:.0}%"),
    }
}

/// 内存，单位 GB。
fn memory(bytes: Option<u64>) -> String {
    bytes.map_or_else(
        || MISSING.to_owned(),
        |bytes| format!("{:.1} GB", bytes as f64 / 1_073_741_824.0),
    )
}

/// 变化率，带正负号；减号用数学减号，与加号等宽。
fn change_text(value: Option<f64>) -> String {
    let Some(value) = value else {
        return MISSING.to_owned();
    };
    // 先取整再看正负：−0.4% 写成 0%，不写成 −0%。
    let percent = (value * 100.0).round() as i64;
    match percent {
        0 => "0%".to_owned(),
        p if p > 0 => format!("+{p}%"),
        p => format!("−{}%", -p),
    }
}

/// 截图用的示例：三个客户端，前 70 秒不限、之后限帧；对比已经做完。
pub fn show_sample(ui: &SettingsWindow, clients: &[EveClient], language: AppLanguage) {
    let points = RefCell::new(Vec::new());
    for second in 0..=120 {
        let limited = second >= 70;
        // 几个不同周期的正弦叠加，看起来像真实负载的起伏。
        let t = f64::from(second);
        let wave = (t / 3.0).sin() * 0.04 + (t / 1.3).sin() * 0.03 + 1.0;
        let (cpu, gpu) = if limited { (118.0, 29.0) } else { (254.0, 85.0) };
        points.borrow_mut().push(LoadPoint {
            at: t,
            cpu: cpu * wave,
            gpu: Some(gpu * wave),
            limited,
        });
    }
    let sample = |cpu, gpu| LoadSample {
        cpu,
        gpu: Some(gpu),
        memory_bytes: 2_600_000_000,
    };
    let mut samples = BTreeMap::new();
    let mut outcome = BTreeMap::new();
    for (index, client) in clients.iter().enumerate() {
        let scale = 1.0 - 0.2 * index as f64;
        samples.insert(client.pid, sample(49.0 * scale, 12.0 * scale));
        let pair = Pair {
            before: sample(106.0 * scale, 35.5 * scale),
            after: sample(49.0 * scale, 12.0 * scale),
        };
        outcome.insert(client.pid, pair);
    }
    let total = Pair {
        before: LoadSample::total(outcome.values().map(|p| &p.before)),
        after: LoadSample::total(outcome.values().map(|p| &p.after)),
    };
    show_live(ui, clients, &samples, &points.borrow(), language);
    let state = CompareState {
        outcome: Some(&Outcome {
            clients: outcome,
            total,
        }),
        ..CompareState::default()
    };
    show_comparison(ui, &state, clients, language);
}

#[cfg(test)]
#[path = "load_tests.rs"]
pub(crate) mod tests;
