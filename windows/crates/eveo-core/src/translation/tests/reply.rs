// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的回复语言、提示词、答复与状态（docs/design-reply-translation.md 2～4 节、6.1 节）。
// 与 shared/fixtures/reply 的用例互补：这里多测边界与全部语言名，用例文件测两端必须一致的结果。

use crate::model::ChannelRef;
use crate::overlay::OverlaySpanStyle;
use crate::translation::Failure;
use crate::translation::reply::prompt::{MAX_SOURCE_CHARACTERS, content, parse, source_text, system_prompt};
use crate::translation::reply::target::{
    ANY_CHANNEL_KEY, channel_key, chip_label, display_name, normalize, resolve,
};
use crate::translation::reply::{ReplyResult, ReplyState, ReplyTerm};

/// 一串语言代码。
fn codes(list: &[&str]) -> Vec<String> {
    list.iter().map(|code| (*code).to_owned()).collect()
}

/// 一个候选术语（样式不进提示词）。
fn term(source: &str, target: &str) -> ReplyTerm {
    ReplyTerm {
        source: source.to_owned(),
        target: target.to_owned(),
        style: OverlaySpanStyle::Slang,
    }
}

// MARK: 回复语言

/// 规范化：第一段是 2 或 3 个 ASCII 字母时有效。
#[test]
fn normalizes_codes() {
    // 只取第一段，后面的文字与地区都不看。
    assert_eq!(normalize(Some("zh-Hans-CN")).as_deref(), Some("zh"));
    assert_eq!(normalize(Some("\tEN_us ")).as_deref(), Some("en"));
    // 3 个字母的代码也有效（粤语）。
    assert_eq!(normalize(Some("yue")).as_deref(), Some("yue"));
    // 空串、太短、太长、第一段为空、带数字、非 ASCII 字母都无效。
    for invalid in ["", "x", "abcd", "-en", "e1", "日本", "ру"] {
        assert_eq!(normalize(Some(invalid)), None, "{invalid}");
    }
    // 没有代码（如模型没报告语言）时也是 None。
    assert_eq!(normalize(None), None);
}

/// 16 种语言有自称，前 8 种与正向翻译相同；其余是代码的大写。
#[test]
fn display_names() {
    let expected = [
        ("zh", "简体中文"),
        ("en", "English"),
        ("ru", "Русский"),
        ("ja", "日本語"),
        ("ko", "한국어"),
        ("fr", "Français"),
        ("de", "Deutsch"),
        ("es", "Español"),
        ("pt", "Português"),
        ("it", "Italiano"),
        ("pl", "Polski"),
        ("uk", "Українська"),
        ("tr", "Türkçe"),
        ("nl", "Nederlands"),
        ("cs", "Čeština"),
        ("sv", "Svenska"),
    ];
    for (code, name) in expected {
        assert_eq!(display_name(code), name);
    }
    // 表外的代码写成大写，不猜语言名。
    assert_eq!(display_name("fi"), "FI");
    assert_eq!(display_name("yue"), "YUE");
    // 语言按钮：箭头加代码的大写。
    assert_eq!(chip_label("ru"), "→ RU");
}

/// 频道键：恰好 1 个频道时按 id 或名字，否则是 `*`。
#[test]
fn channel_keys() {
    // 没有频道时所有频道共用一项。
    assert_eq!(channel_key(&[]), ANY_CHANNEL_KEY);
    // 有 id 时按 id（转小写）；id 为空串时按名字。
    assert_eq!(channel_key(&[ChannelRef::new("Fleet", Some("Fleet"))]), "fleet");
    assert_eq!(
        channel_key(&[ChannelRef::new(" Intel.Delve ", None)]),
        "name:intel.delve"
    );
    assert_eq!(channel_key(&[ChannelRef::new("Ops", Some(""))]), "name:ops");
    // 多于 1 个频道时分不清回复的是哪个频道，共用一项。
    let two = [ChannelRef::new("A", None), ChannelRef::new("B", None)];
    assert_eq!(channel_key(&two), ANY_CHANNEL_KEY);
}

/// 取语言的四条规则按顺序。
#[test]
fn resolves_in_order() {
    // 第 1 条胜过手动选的与最近的。
    assert_eq!(resolve("zh", Some("ja-JP"), Some("de"), &codes(&["ru"])), "ja");
    // 第 1 条与源语言相同时不算；第 2 条与源语言相同也照办。
    assert_eq!(resolve("zh", Some("zh"), Some("zh-TW"), &codes(&["ru"])), "zh");
    // 第 2 条无效时看最近的。
    assert_eq!(resolve("zh", None, Some("auto"), &codes(&["ru"])), "ru");
    // 第 3 条：最多的胜出；不算源语言。
    assert_eq!(
        resolve("ru", None, None, &codes(&["ru", "ru", "de", "fr", "de"])),
        "de"
    );
    // 都没有时是英文；源语言就是英文时也是英文。
    assert_eq!(resolve("zh", None, None, &[]), "en");
    assert_eq!(resolve("en", None, None, &codes(&["en"])), "en");
}

/// 第 3 条：并列时取最后出现得更晚的；只看最后 20 条有效代码。
#[test]
fn resolves_recent_ties_and_window() {
    // 2 比 2 并列：最后一条是谁，就取谁。
    assert_eq!(resolve("zh", None, None, &codes(&["fr", "de", "de", "fr"])), "fr");
    assert_eq!(resolve("zh", None, None, &codes(&["de", "fr", "fr", "de"])), "de");
    // 21 条：最早的一条 de 不算，de 与 fr 各 10 条并列，fr 最后出现得更晚。
    let mut recent = vec!["de".to_owned()];
    recent.extend((0..10).flat_map(|_| ["de".to_owned(), "fr".to_owned()]));
    assert_eq!(resolve("zh", None, None, &recent), "fr");
}

// MARK: 提示词

/// 系统提示：带核对时最后一行要求 back，并写明直译回源语言；不带时只要求 text。
#[test]
fn system_prompt_variants() {
    // 源语言与回复语言都换成语言名。
    let with_back = system_prompt("zh", "ru", true);
    assert!(with_back.starts_with(
        "你是 EVE Online 玩家的游戏内聊天翻译。玩家用简体中文写了一句要发到游戏频道里的话，把它翻译成Русский。\n规则：\n"
    ));
    assert!(with_back.contains("使用Русский玩家常用的缩写与行话"));
    assert!(with_back.ends_with(
        "只输出一个 JSON 对象：{\"text\": \"译文\", \"back\": \"把译文直译回简体中文，让玩家核对意思\"}，不输出其他文字。back 里的术语用「术语」中的原文写法。"
    ));
    // 不要核对时最后一行更短，模型只需答 text。
    let without = system_prompt("zh", "ru", false);
    assert!(without.ends_with("只输出一个 JSON 对象：{\"text\": \"译文\"}，不输出其他文字。"));
    // 两种只差最后一行；规则共 5 条，总共 8 行。
    assert_eq!(with_back.lines().count(), 8);
    assert_eq!(
        with_back.lines().take(7).collect::<Vec<_>>(),
        without.lines().take(7).collect::<Vec<_>>()
    );
}

/// 原文的处理：去首尾空白，换行换成空格（`\r\n` 算一个），截到 500 个字符；中间的空白不合并。
#[test]
fn source_text_rules() {
    // 首尾的换行先去掉；中间每个换行各换成一个空格；两个空格保留。
    assert_eq!(source_text("\n  a\r\nb\rc\u{2028}d  e \n"), "a b c d  e");
    // 截断按字符（字素）计，不按字节。
    let long = "é".repeat(MAX_SOURCE_CHARACTERS + 3);
    assert_eq!(source_text(&long).chars().count(), MAX_SOURCE_CHARACTERS);
    // 只有空白时是空串（控制器在提交前就会拦下）。
    assert_eq!(source_text("   "), "");
}

/// 用户消息：术语一段在前，每项一行，空一行后是原文；没有术语时只有原文。ids 为空。
#[test]
fn user_message_layout() {
    let with_terms = content(
        "吉他蹲门",
        &[term("吉他", "Jita"), term("蹲门", "gate camp")],
        "zh",
        "en",
        true,
    );
    assert_eq!(
        with_terms.user,
        "术语：\n- 吉他 → Jita\n- 蹲门 → gate camp\n\n原文：\n{\"text\":\"吉他蹲门\"}"
    );
    assert!(with_terms.ids.is_empty());
    // 反斜杠与双引号按 JSON 转义，斜杠与尖括号不转义；不带核对时系统提示用短的最后一行。
    let plain = content("a\\b \"c\" </d>", &[], "en", "ru", false);
    assert_eq!(plain.user, "原文：\n{\"text\":\"a\\\\b \\\"c\\\" </d>\"}");
    assert_eq!(plain.system, system_prompt("en", "ru", false));
}

// MARK: 答复

/// 解析：取最外层的花括号；text 与 back 换行换成空格、去首尾空白。
#[test]
fn parses_answers() {
    let answer = parse("```\n{\"text\": \"x\\nup \", \"back\": \"\\t有人 \\r\\n开诱导\"}\n```").unwrap();
    // 代码块标记被丢掉；换行换成空格后去首尾空白。
    assert_eq!(answer.text, "x up");
    // `\r\n` 换成一个空格，与前面的空格合起来是两个（不合并）。
    assert_eq!(answer.back.as_deref(), Some("有人  开诱导"));
    // back 是 null 或空串时当作没有。
    assert_eq!(parse("{\"text\":\"o7\",\"back\":null}").unwrap().back, None);
    assert_eq!(parse("{\"text\":\"o7\",\"back\":\"\"}").unwrap().back, None);
}

/// 解析失败都是 MalformedAnswer。
#[test]
fn malformed_answers() {
    // 数组里的对象仍能取出：规则只看第一个 `{` 到最后一个 `}`（4.3 节）。
    assert_eq!(parse("[{\"text\":\"a\"}]").map(|a| a.text), Ok("a".to_owned()));
    for bad in [
        "",
        "}{",
        "{}",
        "{\"text\":null}",
        "{\"text\":[\"a\"]}",
        "{\"text\":\"\\n\"}",
        "[\"a\"]",
    ] {
        assert_eq!(parse(bad), Err(Failure::MalformedAnswer), "{bad}");
    }
}

// MARK: 状态

/// 状态里的原文与两个判断。
#[test]
fn state_accessors() {
    // 默认是 Idle：没有卡片，也没有原文。
    let idle = ReplyState::default();
    assert!(idle.is_idle() && !idle.is_translating());
    assert_eq!(idle.source(), None);
    let translating = ReplyState::Translating {
        source: "蹲门".to_owned(),
    };
    assert!(translating.is_translating());
    assert_eq!(translating.source(), Some("蹲门"));
    // Done 的原文在结果里。
    let done = ReplyState::Done(ReplyResult {
        source: "蹲门".to_owned(),
        text: "gate camp".to_owned(),
        back: None,
        target: "en".to_owned(),
        spans: Vec::new(),
        is_copied: false,
    });
    assert_eq!(done.source(), Some("蹲门"));
    // 失败时原文保留，用户可以重试或改了再提交。
    let failed = ReplyState::Failed {
        source: "蹲门".to_owned(),
        failure: Failure::MissingKey,
    };
    assert_eq!(failed.source(), Some("蹲门"));
    assert!(!failed.is_idle());
}
