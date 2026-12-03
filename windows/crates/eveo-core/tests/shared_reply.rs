// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的一致性测试：读 shared/fixtures/reply/cases.json，逐组断言（docs/design-reply-translation.md 10 节）。
// macOS 端的对应测试是 SharedReplyFixtureTests.swift。JSON 的结构写在 shared/fixtures/reply/README.md。
// - normalize、channelKey、resolve：回复语言的规则（reply::target）。
// - prompt、parse：提示词的逐字结果与答复的解析（reply::prompt）。
// - glossary：用生成的行话对照表（glossary_data::ENTRIES）匹配。
// - candidates：用仓库里的 shared/static/eve-static.json 与行话对照表；用例写 staticData: false 时不用星图数据。
// - highlight：译文的分段（reply::terms::highlight）。
// - restore：核对行里的术语换回原文写法（reply::terms::restore）。

//! 与 macOS 共用的回复翻译用例。

use std::path::PathBuf;
use std::sync::OnceLock;

use eveo_core::model::ChannelRef;
use eveo_core::overlay::OverlaySpanStyle;
use eveo_core::static_data::EveStaticData;
use eveo_core::static_data::glossary::GlossaryMatcher;
use eveo_core::translation::Failure;
use eveo_core::translation::reply::{ReplyTerm, prompt, target, terms};
use serde_json::{Value, json};

/// 仓库根目录。crate 在 windows/crates/eveo-core，往上三级。
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// 读用例文件。
fn load() -> Value {
    let path = root().join("shared/fixtures/reply/cases.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 {}：{e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{} 格式不对：{e}", path.display()))
}

/// 仓库里的星图数据，解码一次后共用（约 750 KB）。
fn static_data() -> &'static EveStaticData {
    static DATA: OnceLock<EveStaticData> = OnceLock::new();
    DATA.get_or_init(|| {
        let path = root().join("shared/static/eve-static.json");
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 {}：{e}", path.display()));
        EveStaticData::decode(&text).unwrap_or_else(|e| panic!("星图数据解不开：{e:?}"))
    })
}

/// 读一组用例；组不存在或为空时失败，免得用例文件改名后测试悄悄变成空跑。
fn group<'a>(value: &'a Value, key: &str) -> &'a Vec<Value> {
    let cases = value[key].as_array().unwrap_or_else(|| panic!("缺少 {key}"));
    assert!(!cases.is_empty(), "{key} 为空");
    cases
}

/// 用例的名字。
fn name(case: &Value) -> &str {
    case["name"].as_str().unwrap_or("?")
}

/// 字符串字段；null 或缺失时为 None。
fn text(value: &Value) -> Option<&str> {
    value.as_str()
}

/// 样式写成用例里的名字：OverlaySpanStyle 的变体名，首字母小写（小驼峰，同 Swift 的 case 名）。
fn style_name(style: OverlaySpanStyle) -> String {
    // 单元变体的 Debug 输出就是变体名，如 SystemHigh。
    let debug = format!("{style:?}");
    let mut chars = debug.chars();
    chars
        .next()
        .map(|first| first.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

/// 由用例里的名字找样式。只认回复翻译会用到的样式；遇到别的名字说明用例写错了。
fn style_named(raw: &str) -> OverlaySpanStyle {
    use OverlaySpanStyle as S;
    // 星系的四档、舰船、两个情报用语、行话与译文。
    let known = [
        S::SystemHigh,
        S::SystemLow,
        S::SystemNull,
        S::SystemUnknown,
        S::Ship,
    ];
    let more = [S::Clear, S::NoVisual, S::Slang, S::Translated];
    known
        .into_iter()
        .chain(more)
        .find(|style| style_name(*style) == raw)
        .unwrap_or_else(|| panic!("不认识的样式 {raw}"))
}

/// normalize：语言代码的规范化。
#[test]
fn normalize_cases() {
    for case in group(&load(), "normalize") {
        // 输入与期望都可以是 null，按 Option 比较。
        let actual = target::normalize(text(&case["input"]));
        assert_eq!(actual.as_deref(), text(&case["expect"]), "{}", name(case));
    }
}

/// 必有的字符串字段；缺失或不是字符串时说明用例写错了。
fn field<'a>(case: &'a Value, key: &str) -> &'a str {
    case[key]
        .as_str()
        .unwrap_or_else(|| panic!("{}：缺少 {key}", name(case)))
}

/// channelKey：频道键。
#[test]
fn channel_key_cases() {
    for case in group(&load(), "channelKey") {
        // 频道按配置文件的写法解码，id 可缺。
        let channels: Vec<ChannelRef> = serde_json::from_value(case["channels"].clone())
            .unwrap_or_else(|e| panic!("{}：{e}", name(case)));
        let actual = target::channel_key(&channels);
        assert_eq!(actual, field(case, "expect"), "{}", name(case));
    }
}

/// resolve：回复语言的四条规则。
#[test]
fn resolve_cases() {
    for case in group(&load(), "resolve") {
        // recent 是旧的在前的代码数组；replyTo 与 override 可以是 null。
        let recent: Vec<String> = serde_json::from_value(case["recent"].clone()).unwrap();
        let (reply_to, override_code) = (text(&case["replyTo"]), text(&case["override"]));
        let actual = target::resolve(field(case, "source"), reply_to, override_code, &recent);
        assert_eq!(actual, field(case, "expect"), "{}", name(case));
    }
}

/// prompt：系统提示与用户消息逐字相同，ids 为空。
#[test]
fn prompt_cases() {
    for case in group(&load(), "prompt") {
        // 样式不进提示词，随便取一个。
        let terms: Vec<ReplyTerm> = case["terms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|term| ReplyTerm {
                source: field(term, "source").to_owned(),
                target: field(term, "target").to_owned(),
                style: OverlaySpanStyle::Slang,
            })
            .collect();
        // source 是源语言（用户写的），target 是回复语言。
        let (source, reply) = (field(case, "source"), field(case, "target"));
        let back_check = case["backCheck"].as_bool().unwrap();
        let content = prompt::content(field(case, "text"), &terms, source, reply, back_check);
        // 两段都逐字比较；失败时 assert_eq 会打出两边的全文。
        let expect = &case["expect"];
        assert_eq!(content.system, field(expect, "system"), "{}：system", name(case));
        assert_eq!(content.user, field(expect, "user"), "{}：user", name(case));
        // 回复只有一句，没有消息编号。
        assert!(content.ids.is_empty(), "{}：ids", name(case));
        // 单独取系统提示与 content 里的相同。
        let system = prompt::system_prompt(source, reply, back_check);
        assert_eq!(system, content.system, "{}", name(case));
    }
}

/// parse：答复的解析，失败只有 malformedAnswer 一种。
#[test]
fn parse_cases() {
    for case in group(&load(), "parse") {
        // 成功写成 {"text", "back"}，失败写成失败的名字；其他种类的失败不应出现。
        let actual = match prompt::parse(field(case, "answer")) {
            Ok(answer) => json!({"text": answer.text, "back": answer.back}),
            Err(Failure::MalformedAnswer) => json!("malformedAnswer"),
            Err(other) => panic!("{}：意外的失败 {other:?}", name(case)),
        };
        assert_eq!(actual, case["expect"], "{}", name(case));
    }
}

/// glossary：用生成的行话对照表匹配，核对每处的词条与原文里的写法。
#[test]
fn glossary_cases() {
    // 用生成的全表：用例同时核对词表的内容与匹配规则。
    let matcher = GlossaryMatcher::shared();
    for case in group(&load(), "glossary") {
        let input = field(case, "text");
        // 范围是字节下标，直接切原文得到匹配到的文字。
        let actual: Vec<Value> = matcher
            .matches(input)
            .into_iter()
            .map(|hit| json!({"id": hit.entry.id, "text": &input[hit.range]}))
            .collect();
        assert_eq!(Value::Array(actual), case["expect"], "{}", name(case));
    }
}

/// candidates：用仓库里的星图数据与行话对照表算候选术语。
#[test]
fn candidates_cases() {
    let glossary = GlossaryMatcher::shared();
    for case in group(&load(), "candidates") {
        // staticData 缺省为 true；为 false 时模拟星图数据读不了的情形。
        let data = (case["staticData"] != json!(false)).then(static_data);
        let found = terms::candidates(field(case, "text"), data, glossary, field(case, "target"));
        // 写成与用例相同的形状再比较，顺序有意义。
        let actual: Vec<Value> = found
            .into_iter()
            .map(
                |term| json!({"source": term.source, "target": term.target, "style": style_name(term.style)}),
            )
            .collect();
        assert_eq!(Value::Array(actual), case["expect"], "{}", name(case));
    }
}

/// highlight：译文按候选的写法分段。
#[test]
fn highlight_cases() {
    for case in group(&load(), "highlight") {
        // 用例只给译文写法与样式；标色不看原文写法，留空。
        let candidates: Vec<ReplyTerm> = case["terms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|term| ReplyTerm {
                source: String::new(),
                target: field(term, "target").to_owned(),
                style: style_named(field(term, "style")),
            })
            .collect();
        // 分段写成与用例相同的形状再比较：文字与样式都要相同，顺序有意义。
        let actual: Vec<Value> = terms::highlight(field(case, "text"), &candidates)
            .into_iter()
            .map(|span| json!({"text": span.text, "style": style_name(span.style)}))
            .collect();
        assert_eq!(Value::Array(actual), case["expect"], "{}", name(case));
    }
}

/// restore：核对行里候选的译文写法换回原文写法。
#[test]
fn restore_cases() {
    for case in group(&load(), "restore") {
        // 还原不看样式；用例只给原文写法与译文写法。
        let candidates: Vec<ReplyTerm> = case["terms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|term| ReplyTerm {
                source: field(term, "source").to_owned(),
                target: field(term, "target").to_owned(),
                style: OverlaySpanStyle::Translated,
            })
            .collect();
        let actual = terms::restore(field(case, "text"), &candidates);
        assert_eq!(Value::String(actual), case["expect"], "{}", name(case));
    }
}
