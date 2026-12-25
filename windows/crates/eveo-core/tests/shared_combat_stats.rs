// SPDX-License-Identifier: GPL-3.0-or-later
//
// 一致性测试：战斗统计（缩略图上的 DPS 提示），用例在 shared/fixtures/combat-stats，与 macOS 共用。
// macOS 端的对应测试是 macos/Tests/EVEOPreviewCoreTests/SharedCombatStatsFixtureTests.swift。
// 结果先换成与用例相同结构的 JSON 再比较，失败时能直接看到差在哪个字段。

//! 与 macOS 共用的战斗统计用例。

use std::collections::BTreeMap;
use std::path::PathBuf;

use eveo_core::combat_log::glyphs::{CombatGlyph, GlyphShape};
use eveo_core::combat_log::present::{
    CombatStatsDisplay, CombatStatsLabel, CombatStatsSegment, compact, display, fit, reserved,
};
use eveo_core::combat_log::sample::{CombatDirection, CombatSample, CombatSampleKind, RepairLayer, sample};
use eveo_core::combat_log::stats::{CombatStatsSnapshot, CombatStatsTracker, DamageStat, RepairStat};
use eveo_core::combat_log::weapons::{WeaponTable, by_keyword};
use eveo_core::model::CombatStatsSettings;
use serde_json::{Value, json};

/// 读 shared/ 下的一个文件。
fn shared(path: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../shared")
        .join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 {}：{e}", path.display()))
}

/// 一组用例。
fn cases(group: &str) -> Vec<Value> {
    let file: Value = serde_json::from_str(&shared("fixtures/combat-stats/cases.json")).expect("用例是 JSON");
    let list = file[group].as_array().expect("用例是数组").clone();
    assert!(!list.is_empty(), "{group} 没有用例");
    list
}

/// 图标的名字。
fn glyph_name(glyph: CombatGlyph) -> &'static str {
    CombatGlyph::ALL
        .iter()
        .find(|(g, _)| *g == glyph)
        .expect("ALL 里有全部图标")
        .1
}

/// 样本换成用例的结构。
fn sample_json(sample: &CombatSample) -> Value {
    let mut out = json!({
        "direction": match sample.direction {
            CombatDirection::Incoming => "incoming",
            CombatDirection::Outgoing => "outgoing",
        },
        "amount": sample.amount,
    });
    match sample.kind {
        CombatSampleKind::Damage => out["kind"] = "damage".into(),
        CombatSampleKind::Repair(layer) => {
            out["kind"] = "repair".into();
            out["layer"] = match layer {
                RepairLayer::Shield => "shield",
                RepairLayer::Armor => "armor",
                RepairLayer::Hull => "hull",
            }
            .into();
        }
    }
    if let Some(weapon) = &sample.weapon {
        out["weapon"] = weapon.as_str().into();
    }
    out
}

/// 用例里的样本。
fn sample_from(v: &Value) -> CombatSample {
    CombatSample {
        direction: match v["direction"].as_str() {
            Some("incoming") => CombatDirection::Incoming,
            _ => CombatDirection::Outgoing,
        },
        kind: match v["layer"].as_str() {
            None => CombatSampleKind::Damage,
            Some("shield") => CombatSampleKind::Repair(RepairLayer::Shield),
            Some("armor") => CombatSampleKind::Repair(RepairLayer::Armor),
            Some(_) => CombatSampleKind::Repair(RepairLayer::Hull),
        },
        amount: v["amount"].as_i64().expect("样本有数字"),
        weapon: v["weapon"].as_str().map(str::to_owned),
    }
}

/// 快照换成用例的结构（不含 idle）。
fn snapshot_json(s: &CombatStatsSnapshot) -> Value {
    let damage = |d: &Option<DamageStat>| {
        d.as_ref()
            .map(|d| json!({"dps": d.dps, "maxHit": d.max_hit, "weapon": d.weapon}))
    };
    let repair = |r: &Option<RepairStat>| {
        r.as_ref()
            .map(|r| json!({"shield": r.shield, "armor": r.armor, "hull": r.hull}))
    };
    json!({
        "incoming": damage(&s.incoming),
        "outgoing": damage(&s.outgoing),
        "repairsIn": repair(&s.repairs_in),
        "repairsOut": repair(&s.repairs_out),
    })
}

/// 用例里的快照。
fn snapshot_from(v: &Value) -> CombatStatsSnapshot {
    let damage = |v: &Value| {
        (!v.is_null()).then(|| DamageStat {
            dps: v["dps"].as_i64().expect("dps"),
            max_hit: v["maxHit"].as_i64().expect("maxHit"),
            weapon: v["weapon"].as_str().map(str::to_owned),
        })
    };
    let repair = |v: &Value| {
        (!v.is_null()).then(|| RepairStat {
            shield: v["shield"].as_i64(),
            armor: v["armor"].as_i64(),
            hull: v["hull"].as_i64(),
        })
    };
    CombatStatsSnapshot {
        incoming: damage(&v["incoming"]),
        outgoing: damage(&v["outgoing"]),
        repairs_in: repair(&v["repairsIn"]),
        repairs_out: repair(&v["repairsOut"]),
    }
}

/// 显示模型换成用例的结构。字号都是整数或半整数，写成整数时与用例的写法一致。
fn display_json(d: &CombatStatsDisplay) -> Value {
    let label = |l| match l {
        CombatStatsLabel::IncomingDps => "incomingDPS",
        CombatStatsLabel::OutgoingDps => "outgoingDPS",
        CombatStatsLabel::Incoming => "incoming",
        CombatStatsLabel::Outgoing => "outgoing",
        CombatStatsLabel::RepairIn => "repairIn",
        CombatStatsLabel::RepairOut => "repairOut",
    };
    let segment = |s: &CombatStatsSegment| match s {
        CombatStatsSegment::Text { text, color } => json!({"text": text, "color": color}),
        CombatStatsSegment::Glyph { glyph, color } => json!({"glyph": glyph_name(*glyph), "color": color}),
    };
    let lines: Vec<Value> = d
        .lines
        .iter()
        .map(|l| {
            let segments: Vec<Value> = l.segments.iter().map(segment).collect();
            json!({"label": label(l.label), "color": l.color, "segments": segments})
        })
        .collect();
    json!({"fontSize": d.font_size as i64, "lines": lines})
}

/// 日志行 → 样本。
#[test]
fn samples() {
    for case in cases("samples") {
        let line = case["line"].as_str().expect("line");
        let got = sample(line).map_or(Value::Null, |s| sample_json(&s));
        assert_eq!(got, case["expect"], "{}", case["name"]);
    }
}

/// 滑动窗口的逐步快照。
#[test]
fn tracker() {
    for case in cases("tracker") {
        let mut tracker = CombatStatsTracker::default();
        for step in case["steps"].as_array().expect("steps") {
            let window = step["window"]
                .as_f64()
                .or(case["window"].as_f64())
                .expect("window");
            let at = step["at"].as_f64().expect("at");
            let record: Vec<CombatSample> = step["record"]
                .as_array()
                .expect("record")
                .iter()
                .map(sample_from)
                .collect();
            tracker.record(record, at, window);
            let mut got = snapshot_json(&tracker.snapshot(at, window));
            got["idle"] = tracker.is_idle(at, window).into();
            assert_eq!(got, step["expect"], "{} @ {at}", case["name"]);
        }
    }
}

/// 数字的紧凑写法。
#[test]
fn format() {
    for case in cases("format") {
        let value = case["value"].as_i64().expect("value");
        assert_eq!(Value::from(compact(value)), case["text"], "{value}");
    }
}

/// 武器名 → 图标。
#[test]
fn classify() {
    for case in cases("classify") {
        let classes: BTreeMap<String, Vec<String>> =
            serde_json::from_value(case["table"].clone()).expect("table");
        let table = WeaponTable::new(classes, 1);
        let got = glyph_name(table.classify(case["weapon"].as_str().expect("weapon")));
        assert_eq!(Value::from(got), case["expect"], "{}", case["name"]);
    }
}

/// 快照与设置 → 显示模型。
#[test]
fn present() {
    let table = WeaponTable::default();
    for case in cases("present") {
        let settings: CombatStatsSettings =
            serde_json::from_value(case["settings"].clone()).expect("settings");
        let snapshot = snapshot_from(&case["snapshot"]);
        let got = display(&snapshot, &settings, |w| table.classify(w));
        let got = got.map_or(Value::Null, |d| display_json(&d));
        assert_eq!(got, case["expect"], "{}", case["name"]);
    }
}

/// 量宽度时数字的预留写法。
#[test]
fn reserving() {
    for case in cases("reserved") {
        let text = case["text"].as_str().expect("text");
        assert_eq!(
            reserved(text),
            case["expect"].as_str().expect("expect"),
            "{}",
            case["name"]
        );
    }
}

/// 窄缩略图的标签与字号。
#[test]
fn fitting() {
    for case in cases("fit") {
        let number = |key: &str| case[key].as_f64().expect("数字");
        let got = fit(
            number("full"),
            number("short"),
            number("available"),
            number("fontSize"),
        );
        let expected = (
            case["shortLabels"].as_bool().expect("shortLabels"),
            number("expect"),
        );
        assert_eq!(got, expected, "{}", case["name"]);
    }
}

/// 图标的几何与基准文件逐个相同。
#[test]
fn glyphs() {
    let file: BTreeMap<String, Value> =
        serde_json::from_str(&shared("fixtures/combat-stats/glyphs.json")).expect("glyphs.json");
    assert_eq!(file.len(), CombatGlyph::ALL.len());
    // 基准里整数写成整数，这里统一成 f32 再比。
    let numbers = |v: &Value| -> Vec<f32> {
        v.as_array()
            .expect("坐标数组")
            .iter()
            .flat_map(|x| x.as_array().cloned().unwrap_or_else(|| vec![x.clone()]))
            .map(|x| x.as_f64().expect("坐标") as f32)
            .collect()
    };
    let flat = |points: &[(f32, f32)]| points.iter().flat_map(|&(x, y)| [x, y]).collect::<Vec<_>>();
    for (glyph, name) in CombatGlyph::ALL {
        let expected = file[name].as_array().expect("图元数组");
        assert_eq!(glyph.shapes().len(), expected.len(), "{name}");
        for (shape, want) in glyph.shapes().iter().zip(expected) {
            let (key, got) = match *shape {
                GlyphShape::Line(points) => ("line", flat(points)),
                GlyphShape::Poly(points) => ("poly", flat(points)),
                GlyphShape::Ring(x, y, r) => ("ring", vec![x, y, r]),
                GlyphShape::Dot(x, y, r) => ("dot", vec![x, y, r]),
            };
            assert_eq!(got, numbers(&want[key]), "{name} 的 {key}");
        }
    }
}

/// 随附的武器数据能读；已由 SDE 生成时，凡是关键词能命中的名称，关键词的结论必须与数据一致。
#[test]
fn bundled_weapons_agree_with_keywords() {
    let table = WeaponTable::from_json(&shared("static/eve-weapons.json"));
    if table.sde_build == 0 {
        return;
    }
    let wrong: Vec<String> = table
        .entries()
        .filter_map(|(name, glyph)| {
            let guess = by_keyword(name)?;
            (guess != glyph).then(|| format!("{name}：数据 {glyph:?}，关键词 {guess:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{} 处不一致：{:#?}", wrong.len(), wrong);
}

/// 内容损坏或格式不认识的数据文件得到空表，归类退回关键词。
#[test]
fn unreadable_weapons_fall_back() {
    for text in [
        "",
        "{}",
        r#"{"format":2,"sdeBuild":1,"classes":{"drone":["Warrior II"]}}"#,
    ] {
        let table = WeaponTable::from_json(text);
        assert_eq!(table, WeaponTable::default());
        assert_eq!(table.classify("Warrior II"), CombatGlyph::Other);
        assert_eq!(table.classify("Nova Rocket"), CombatGlyph::Missile);
    }
}
