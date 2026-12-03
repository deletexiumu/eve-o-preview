// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复语言的规则，对应 macOS 的 ReplyTargetRules（docs/design-reply-translation.md 3 节、2 节）：
// - normalize：语言代码的规范化。去首尾空白、转小写，取第一个 `-` 或 `_` 之前的部分；
//   结果是 2 或 3 个 ASCII 小写字母时有效。`zh-CN`、`ZH_tw` 都得到 `zh`。
// - display_name：写进提示词与菜单的语言名，16 种有自称，其余是代码的大写。前 8 种与正向翻译的
//   prompt::language_name 相同。
// - chip_label：语言按钮的文字，`→ ` 加代码的大写。
// - channel_key：`reply.targets` 的键。翻译频道恰好 1 个时按这个频道，否则是 `*`。
// - resolve：按顺序取第一个成立的：回复的那条消息的语言、用户手动选的语言、最近消息里最多的语言、英文。

//! 回复语言的代码、名称、频道键与自动选择。

use std::collections::HashMap;

use crate::model::{AppLanguage, ChannelRef};
use crate::support::{StringEnum, text};
use crate::translation::prompt::language_name;

/// 自动取语言时看最近几条消息（3.2 节第 3 条）。
pub const RECENT_LIMIT: usize = 20;
/// 什么都取不到时的回复语言。
pub const FALLBACK: &str = "en";
/// 翻译频道不是恰好 1 个时的频道键。
pub const ANY_CHANNEL_KEY: &str = "*";

/// 界面 8 种语言以外、有自称的语言（3.1 节的表）。
const EXTRA_NAMES: [(&str, &str); 8] = [
    ("pt", "Português"),
    ("it", "Italiano"),
    ("pl", "Polski"),
    ("uk", "Українська"),
    ("tr", "Türkçe"),
    ("nl", "Nederlands"),
    ("cs", "Čeština"),
    ("sv", "Svenska"),
];

/// 语言代码的规范化（3.1 节）：去首尾空白、转小写，取第一个 `-` 或 `_` 之前的部分；
/// 是 2 或 3 个 ASCII 小写字母时返回它，否则返回 None。
pub fn normalize(code: Option<&str>) -> Option<String> {
    let lowered = text::trim_whitespace_and_newlines(code?).to_lowercase();
    // 只取第一段：`-zh` 的第一段是空串，结果是 None。
    let primary = lowered.split(['-', '_']).next().unwrap_or("");
    let valid = (2..=3).contains(&primary.len()) && primary.bytes().all(|b| b.is_ascii_lowercase());
    valid.then(|| primary.to_owned())
}

/// 语言名，写进提示词与菜单（3.1 节）：表里的 16 种是语言的自称，其余返回代码的大写（如 `FI`）。
pub fn display_name(code: &str) -> String {
    if let Some(language) = AppLanguage::from_raw(code) {
        return language_name(language).to_owned();
    }
    EXTRA_NAMES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or_else(|| code.to_uppercase(), |(_, name)| (*name).to_owned())
}

/// 语言按钮的文字：`→ ` 加代码的大写，如 `→ RU`。
pub fn chip_label(code: &str) -> String {
    format!("→ {}", code.to_uppercase())
}

/// 频道键（2 节）：翻译频道恰好 1 个时，`id` 非空取 `id` 的小写，否则取 `name:` 加名字去首尾空白后的小写；
/// 0 个或多于 1 个时是 `*`。
pub fn channel_key(channels: &[ChannelRef]) -> String {
    let [channel] = channels else {
        return ANY_CHANNEL_KEY.to_owned();
    };
    match channel.id.as_deref() {
        Some(id) if !id.is_empty() => id.to_lowercase(),
        _ => format!(
            "name:{}",
            text::trim_whitespace_and_newlines(&channel.name).to_lowercase()
        ),
    }
}

/// 取回复语言（3.2 节），按顺序取第一个成立的：
/// 1. `reply_to`（用户对着某条消息选了「回复这一条…」，那条消息的原文语言）规范化后有值且不等于 `source`。
/// 2. `override_code`（`reply.targets[频道键]`）规范化后有值。不排除与 `source` 相同的值：用户手动选的照办。
/// 3. `recent` 里最多的语言。`recent` 是活动角色在翻译缓冲里阶段是 Done 的消息的原文语言代码，旧的在前，
///    由调用方按阶段挑好；这里只算规范化后有值、不等于 `source` 的，取其中最后 20 条，数量最多的胜出，
///    数量相同时取最后出现得更晚的。
/// 4. `en`。
///
/// `source` 是源语言的代码（AppLanguage 的原始值）。
pub fn resolve(
    source: &str,
    reply_to: Option<&str>,
    override_code: Option<&str>,
    recent: &[String],
) -> String {
    if let Some(code) = normalize(reply_to).filter(|code| code != source) {
        return code;
    }
    if let Some(code) = normalize(override_code) {
        return code;
    }
    most_frequent(source, recent).unwrap_or_else(|| FALLBACK.to_owned())
}

/// 3.2 节第 3 条：最近 20 条有效代码里数量最多的；并列时取最后一次出现更晚的。没有有效代码时为 None。
fn most_frequent(source: &str, recent: &[String]) -> Option<String> {
    let valid: Vec<String> = recent
        .iter()
        .filter_map(|code| normalize(Some(code)))
        .filter(|code| code != source)
        .collect();
    let window = &valid[valid.len().saturating_sub(RECENT_LIMIT)..];
    // 代码 → （数量，最后一次出现的位置）。
    let mut tally: HashMap<&str, (usize, usize)> = HashMap::new();
    for (position, code) in window.iter().enumerate() {
        let entry = tally.entry(code.as_str()).or_insert((0, position));
        entry.0 += 1;
        entry.1 = position;
    }
    // 数量大的胜出，数量相同时位置大的（出现得更晚的）胜出；位置互不相同，结果唯一。
    tally
        .into_iter()
        .max_by_key(|(_, (count, last))| (*count, *last))
        .map(|(code, _)| code.to_owned())
}
