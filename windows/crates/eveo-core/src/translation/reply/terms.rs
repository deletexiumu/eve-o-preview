// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的候选术语、译文的标色与核对行的术语还原，对应 macOS 的 ReplyTerms
// （docs/design-reply-translation.md 5.4 节、5.6 节、5.7 节）。
//
// candidates：应用不替换原文，只把「原文里可能是术语的写法 → 它在回复语言里的写法」列给模型，由模型按上下文
// 决定是否采用（1 节 R5）。四步：
// 1. 星图术语（TermMatcher，经 rules::valid_matches）：官方名按回复语言取（回复语言不是 AppLanguage 时取英文名）；
//    情报用语 clear 写成 clr，noVisual 写成 nv。
// 2. 舰船短名（EveStaticData::short_ship_names）：在第 1 步没占住的范围里，每个汉字位置试最长的短名。
// 3. 行话（GlossaryMatcher）：与前两步的范围不重叠的；写法是 names[回复语言]，没有时取英文写法。
// 4. 原文写法与译文写法不区分大小写相同的丢掉；原文写法不区分大小写相同的只留第一个。
// 顺序是第 1、2、3 步各自按出现的先后。没有星图数据时第 1、2 步为空。
//
// highlight：在译文里找每个候选的译文写法（至少 2 个字符），不区分大小写；写法不含汉字、假名、谚文时要求前后
// 都不紧挨字母或数字。全部范围按起点排序，起点相同时长的在前，与前面重叠的丢掉。命中的用候选的样式，其余是
// Translated；没有命中时整句是一段 Translated。
//
// restore：核对行里候选的译文写法换回原文写法（5.7 节），找法与 highlight 相同。
//
// 「字母或数字」这里按 Unicode 判断，但不把汉字、假名、谚文算进去（同 5.2 节切词的规则）：中文译文里的
// `去HED-GP了` 仍能标出 HED-GP。不区分大小写的比较逐个字符做简单的小写折叠，范围始终是原文的字节下标。

//! 候选术语与译文的标色。

use std::ops::Range;

use super::ReplyTerm;
use crate::intel::presenter::system_span;
use crate::model::AppLanguage;
use crate::overlay::{OverlaySpan, OverlaySpanStyle};
use crate::static_data::glossary::{GlossaryMatcher, is_glossary_word_character};
use crate::static_data::lexicon::is_cjk;
use crate::static_data::matcher::{IntelWord, TermKind, TermMatch};
use crate::static_data::{EveStaticData, ShipName};
use crate::support::StringEnum;
use crate::support::text;
use crate::translation::rules::{source_spelling, valid_matches};

/// 标色时译文写法至少几个字符。
pub const MIN_HIGHLIGHT_CHARACTERS: usize = 2;

/// 原文里的候选术语（5.4 节）。`target` 是回复语言的代码。
pub fn candidates(
    text: &str,
    data: Option<&EveStaticData>,
    glossary: &GlossaryMatcher,
    target: &str,
) -> Vec<ReplyTerm> {
    // 回复语言是界面支持的 8 种之一时，官方名取这种语言的译名；否则取英文名。
    let language = AppLanguage::from_raw(target);
    let mut terms = Vec::new();
    // 前两步占住的字节范围，第 3 步不再用。
    let mut taken: Vec<Range<usize>> = Vec::new();
    if let Some(data) = data {
        // 第 1 步：星图术语。valid_matches 去掉越界与重叠的匹配，顺序按出现的先后。
        let matches = data.matcher.matches(text);
        for term in valid_matches(&matches, text) {
            taken.push(term.range.clone());
            terms.push(ReplyTerm {
                source: source_spelling(term, text).to_owned(),
                target: official_name(term, language),
                style: term_style(term, data),
            });
        }
        // 第 2 步：舰船短名，只在第 1 步没占住的地方找；找到的也占住，第 3 步不再用。
        for (range, ship) in short_ship_matches(text, data, &taken) {
            terms.push(ReplyTerm {
                source: text[range.clone()].to_owned(),
                target: ship_name(ship, language),
                style: OverlaySpanStyle::Ship,
            });
            taken.push(range);
        }
    }
    // 第 3 步：行话。与前两步重叠的丢掉：官方名与短名更确定，行话只补它们没认出的部分。
    for hit in glossary.matches(text) {
        if taken.iter().any(|range| overlaps(range, &hit.range)) {
            continue;
        }
        terms.push(ReplyTerm {
            source: text[hit.range.clone()].to_owned(),
            target: hit.entry.name_or_english(target).to_owned(),
            style: OverlaySpanStyle::Slang,
        });
    }
    // 第 4 步：去掉不用告诉模型的项与重复的原文写法。
    deduplicated(terms)
}

/// 译文的分段（5.6 节）：命中候选的译文写法的范围用候选的样式，其余是 Translated。
pub fn highlight(text: &str, terms: &[ReplyTerm]) -> Vec<OverlaySpan> {
    // cursor 是已输出到的字节下标：命中之间的空隙补成 Translated。
    let mut spans = Vec::new();
    let mut cursor = 0;
    for (start, end, index) in target_hits(text, terms) {
        if start > cursor {
            spans.push(OverlaySpan::new(
                &text[cursor..start],
                OverlaySpanStyle::Translated,
            ));
        }
        spans.push(OverlaySpan::new(&text[start..end], terms[index].style));
        cursor = end;
    }
    // 最后一处命中之后的文字；没有任何命中时整句（含空串）是一段 Translated。
    if cursor < text.len() || spans.is_empty() {
        spans.push(OverlaySpan::new(&text[cursor..], OverlaySpanStyle::Translated));
    }
    spans
}

/// 核对行里的术语换回原文的写法（5.7 节）：模型把译文直译回来时，常把术语留成译文里的写法
/// （如 `别走Jita`），这里按与 [`highlight`] 相同的规则找出候选的译文写法，换成候选的原文写法（`别走吉他`）。
/// 原文写法为空的候选不换。
pub fn restore(text: &str, terms: &[ReplyTerm]) -> String {
    let mut restored = String::with_capacity(text.len());
    let mut cursor = 0;
    for (start, end, index) in target_hits(text, terms) {
        restored.push_str(&text[cursor..start]);
        let source = terms[index].source.as_str();
        // 没有原文写法时保留核对行里原来的文字。
        restored.push_str(if source.is_empty() {
            &text[start..end]
        } else {
            source
        });
        cursor = end;
    }
    restored.push_str(&text[cursor..]);
    restored
}

/// 候选的译文写法在 text 里出现的位置（5.6 节的规则），按起点排好、互不重叠。
/// 每项是（起点，终点，候选的下标），起点与终点是字节下标。
fn target_hits(text: &str, terms: &[ReplyTerm]) -> Vec<(usize, usize, usize)> {
    // 逐个字符比较，下标是字符下标；每个字符另带它在原文里的字节下标，切原文时用。
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut hits: Vec<(usize, usize, usize)> = Vec::new();
    for (index, term) in terms.iter().enumerate() {
        // 1 个字符的写法（如单个字母）太容易误中，不算。
        let needle: Vec<char> = term.target.chars().collect();
        if needle.len() < MIN_HIGHLIGHT_CHARACTERS {
            continue;
        }
        // 写法里没有汉字、假名、谚文时看词的边界，免得 `nv` 标进 `envoy` 里。
        let needs_boundary = !needle.iter().copied().any(is_cjk);
        // 找全部出现的位置：每个字符位置都试一次，重叠的命中留到排序后再挑。
        for start in 0..chars.len() {
            let Some(end) = match_at(&chars, start, &needle) else {
                continue;
            };
            if needs_boundary && !at_boundary(&chars, start, end) {
                continue;
            }
            // 终点是下一个字符的字节下标；匹配到文字末尾时是文字的长度。
            let byte_end = chars.get(end).map_or(text.len(), |(offset, _)| *offset);
            hits.push((chars[start].0, byte_end, index));
        }
    }
    // 按起点排序，起点相同时长的在前（再相同时候选靠前的在前）；与前面留下的重叠的丢掉。
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    let mut cursor = 0;
    hits.retain(|&(start, end, _)| {
        // 起点落在前一处命中里：与前面重叠，丢掉。
        if start < cursor {
            return false;
        }
        cursor = end;
        true
    });
    hits
}

// MARK: 候选术语

/// 第 1 步的译文写法：情报用语是固定的缩写；其余按回复语言取名称，回复语言不是 AppLanguage 时取英文名。
fn official_name(term: &TermMatch, language: Option<AppLanguage>) -> String {
    match term.kind {
        TermKind::IntelWord(IntelWord::Clear) => "clr".to_owned(),
        TermKind::IntelWord(IntelWord::NoVisual) => "nv".to_owned(),
        _ => language
            .map_or(term.english.as_str(), |l| term.name_in(l))
            .to_owned(),
    }
}

/// 舰船按回复语言的名称，回复语言不是 AppLanguage 时取英文名。
fn ship_name(ship: &ShipName, language: Option<AppLanguage>) -> String {
    language
        .map_or(ship.name.as_str(), |l| ship.name_in(l))
        .to_owned()
}

/// 第 1 步的样式（5.4 节）：舰船与舰船分组是 Ship；星系按安全等级（规则同预警的显示）；星域是 SystemUnknown；
/// 情报用语取同名的样式。
fn term_style(term: &TermMatch, data: &EveStaticData) -> OverlaySpanStyle {
    match term.kind {
        TermKind::Ship(_) | TermKind::ShipGroup(_) => OverlaySpanStyle::Ship,
        // 星系的样式与预警浮窗相同：借用预警的 system_span，只取它的样式，语言不影响样式。
        TermKind::System(id) => data.system(id).map_or(OverlaySpanStyle::SystemUnknown, |system| {
            system_span(system, AppLanguage::En).style
        }),
        TermKind::Region(_) => OverlaySpanStyle::SystemUnknown,
        TermKind::IntelWord(IntelWord::Clear) => OverlaySpanStyle::Clear,
        TermKind::IntelWord(IntelWord::NoVisual) => OverlaySpanStyle::NoVisual,
    }
}

/// 第 2 步：在没被占住的范围里，每个汉字（含假名、谚文）位置试最长的舰船短名，匹配后跳到匹配的末尾。
fn short_ship_matches<'d>(
    text: &str,
    data: &'d EveStaticData,
    taken: &[Range<usize>],
) -> Vec<(Range<usize>, &'d ShipName)> {
    // 最长的短名有几个字：每个位置至多试这么长。没有短名（数据里没有中文名）时什么都找不到。
    let names = data.short_ship_names();
    let Some(longest) = names.keys().map(|name| name.chars().count()).max() else {
        return Vec::new();
    };
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    // 字符下标 → 字节下标，多一项是文字的长度。
    let offset = |index: usize| chars.get(index).map_or(text.len(), |(offset, _)| *offset);
    // 这个字符是否没被第 1 步占住（按字符的起点判断，范围的边界都在字符边界上）。
    let free = |index: usize| {
        let byte = chars[index].0;
        !taken.iter().any(|range| range.contains(&byte))
    };
    let mut found = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        // 短名都是中文，只从汉字的位置开始试；被占住的位置跳过。
        if !is_cjk(chars[index].1) || !free(index) {
            index += 1;
            continue;
        }
        // 从最长的可能长度试起（短名至少 2 个字）；短名整个都要落在没被占住的范围里。
        let hit = (2..=longest.min(chars.len() - index)).rev().find_map(|length| {
            if !(index..index + length).all(free) {
                return None;
            }
            let ship = data.short_ship(&text[offset(index)..offset(index + length)])?;
            Some((length, ship))
        });
        // 命中后跳过整个短名，结果互不重叠；没命中时看下一个字。
        match hit {
            Some((length, ship)) => {
                found.push((offset(index)..offset(index + length), ship));
                index += length;
            }
            None => index += 1,
        }
    }
    found
}

/// 第 4 步：原文写法与译文写法不区分大小写相同的丢掉；原文写法不区分大小写相同的只留第一个。
fn deduplicated(terms: Vec<ReplyTerm>) -> Vec<ReplyTerm> {
    let mut result: Vec<ReplyTerm> = Vec::new();
    for term in terms {
        // 写法不变的术语（如英文回复里的 Jita）告诉模型也没用，只占提示词的长度。
        if text::eq_ignore_case(&term.source, &term.target) {
            continue;
        }
        // 同一个写法在原文里出现多次（或几步都认出了它）只列一次，留先出现的那一步的结果。
        if result
            .iter()
            .any(|kept| text::eq_ignore_case(&kept.source, &term.source))
        {
            continue;
        }
        result.push(term);
    }
    result
}

/// 两个字节范围是否重叠。
fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

// MARK: 标色

/// 译文从字符下标 start 起是否是 needle（逐个字符不区分大小写）；是时返回匹配的终点（字符下标）。
fn match_at(chars: &[(usize, char)], start: usize, needle: &[char]) -> Option<usize> {
    // 逐个字符比较，长度按字符数算：简单的小写折叠不改变字符数（`ß` 这类特例不考虑）。
    let end = start + needle.len();
    if end > chars.len() {
        return None;
    }
    let equal = chars[start..end]
        .iter()
        .zip(needle)
        .all(|(&(_, a), &b)| a == b || a.to_lowercase().eq(b.to_lowercase()));
    equal.then_some(end)
}

/// 范围 start..end（字符下标）前后是否都不紧挨字母或数字（汉字、假名、谚文不算）。
fn at_boundary(chars: &[(usize, char)], start: usize, end: usize) -> bool {
    // 前一个字符：范围在开头时没有，算边界。
    let before = start
        .checked_sub(1)
        .is_some_and(|i| is_glossary_word_character(chars[i].1));
    // 后一个字符：范围在末尾时没有，算边界。
    let after = chars
        .get(end)
        .is_some_and(|&(_, c)| is_glossary_word_character(c));
    !before && !after
}
