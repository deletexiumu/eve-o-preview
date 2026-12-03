// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的候选术语与译文标色（docs/design-reply-translation.md 5.4 节、5.6 节）。
// 星图数据用 static_data 测试里的小夹具（Jita 吉他、Naga 娜迦级、虫洞 Thera 席拉、星域 The Forge 伏尔戈等），
// 行话用生成的全表（只引用蹲门、诱导这类稳定的词条）。

use crate::overlay::{OverlaySpan, OverlaySpanStyle as S};
use crate::static_data::EveStaticData;
use crate::static_data::glossary::GlossaryMatcher;
use crate::static_data::tests::data;
use crate::translation::reply::ReplyTerm;
use crate::translation::reply::terms::{candidates, highlight};

/// 一个候选写成（原文写法，译文写法，样式），断言失败时容易看。
type Simple = (String, String, S);

/// 用生成的行话全表算候选术语，写成（原文写法，译文写法，样式）。
fn run(text: &str, data: Option<&EveStaticData>, target: &str) -> Vec<Simple> {
    candidates(text, data, GlossaryMatcher::shared(), target)
        .into_iter()
        .map(|term| (term.source, term.target, term.style))
        .collect()
}

/// 一个（原文写法，译文写法，样式）。
fn expect(source: &str, target: &str, style: S) -> Simple {
    (source.to_owned(), target.to_owned(), style)
}

/// 标色用的候选：只有译文写法与样式，原文写法不参与标色。
fn mark(target: &str, style: S) -> ReplyTerm {
    ReplyTerm {
        source: String::new(),
        target: target.to_owned(),
        style,
    }
}

/// 三步的顺序：星图术语、短名、行话各自按出现的先后；与原文写法相同的丢掉。
#[test]
fn candidates_follow_step_order() {
    let data = data();
    // 吉他是官方名，dictor 是星图的舰船缩写（拦截舰分组），娜迦是短名，蹲门是行话；
    // HED-GP 没有英文以外的名字，写法不变，丢掉。
    let expected = vec![
        expect("吉他", "Jita", S::SystemHigh),
        expect("dictor", "Interdictor", S::Ship),
        expect("娜迦", "Naga", S::Ship),
        expect("蹲门", "gate camp", S::Slang),
    ];
    assert_eq!(run("吉他有娜迦，HED-GP 蹲门 dictor", Some(&data), "en"), expected);
}

/// 回复语言是界面语言时取那种语言的名称，没有译名时取英文名（与原文相同则丢掉）。
#[test]
fn candidates_use_reply_language() {
    let data = data();
    // 夹具里 Jita 没有日文名，取英文名后与原文相同，丢掉；诱导没有日文写法，取英文写法后也与原文相同。
    let japanese = run("Naga at Jita, cyno", Some(&data), "ja");
    assert_eq!(japanese, vec![expect("Naga", "ナーガ", S::Ship)]);
    // 回复中文：Naga 换成中文名；诱导的中文写法与原文相同，丢掉。
    let chinese = run("Naga 诱导", Some(&data), "zh");
    assert_eq!(chinese, vec![expect("Naga", "娜迦级", S::Ship)]);
}

/// 星系的样式按安全等级；虫洞与星域是 SystemUnknown。
#[test]
fn candidate_styles() {
    let data = data();
    // 席拉是虫洞星系，伏尔戈是星域，纳伽的安全等级 0.034 显示为 0.1，算低安。
    let expected = vec![
        expect("席拉", "Thera", S::SystemUnknown),
        expect("伏尔戈", "The Forge", S::SystemUnknown),
        expect("纳伽", "Naga", S::SystemLow),
    ];
    assert_eq!(run("席拉 伏尔戈 纳伽", Some(&data), "en"), expected);
}

/// 短名不进第 1 步占住的范围；没有星图数据时只有行话。
#[test]
fn short_names_and_missing_data() {
    let data = data();
    // 全名已由第 1 步认出，里面的「娜迦」不再作为短名出现。
    assert_eq!(
        run("娜迦级", Some(&data), "en"),
        vec![expect("娜迦级", "Naga", S::Ship)]
    );
    // 没有星图数据：官方名与短名都认不出，只剩行话。
    let without = run("吉他娜迦蹲门", None, "en");
    assert_eq!(without, vec![expect("蹲门", "gate camp", S::Slang)]);
    // 空原文没有候选。
    assert!(run("", Some(&data), "en").is_empty());
}

/// 标色：不区分大小写，找全部位置；拉丁写法看边界，含汉字的写法不看。
#[test]
fn highlight_boundaries() {
    // envoy 里的 nv 紧挨字母，不标；单独的 NV 不区分大小写，标。吉他前后都是汉字，照标。
    let terms = [mark("nv", S::NoVisual), mark("吉他", S::SystemHigh)];
    let expected = vec![
        OverlaySpan::new("envoy ", S::Translated),
        OverlaySpan::new("NV", S::NoVisual),
        OverlaySpan::new(" 去", S::Translated),
        OverlaySpan::new("吉他", S::SystemHigh),
        OverlaySpan::new("了", S::Translated),
    ];
    assert_eq!(highlight("envoy NV 去吉他了", &terms), expected);
}

/// 标色：起点相同时长的在前，重叠的丢掉；整句命中时只有一段。
#[test]
fn highlight_overlaps() {
    // 两个写法从同一处开始：长的先留下，短的与它重叠，丢掉。
    let terms = [mark("Naga", S::Ship), mark("naga navy", S::Slang)];
    let whole = vec![OverlaySpan::new("Naga Navy", S::Slang)];
    assert_eq!(highlight("Naga Navy", &terms), whole);
    // 没有可标的候选时整句是一段译文。
    assert_eq!(highlight("o7", &[]), vec![OverlaySpan::new("o7", S::Translated)]);
}
