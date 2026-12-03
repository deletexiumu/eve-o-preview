// SPDX-License-Identifier: GPL-3.0-or-later
//
// 行话的匹配，对应 macOS 的 GlossaryMatcher.swift（docs/design-reply-translation.md 5.2 节）。
// 数据是 shared/lexicon/glossary.toml 生成的 glossary_data::ENTRIES（5.1 节）；这里只建索引与扫描，是纯函数。
//
// 索引：每个词条的每个别名各建一个键。
// - 字符键：含汉字、假名或谚文的别名，原样作键（不转小写）。
// - 词键：其余别名。转小写，按「字母或数字」切成词，用一个空格连接。「字母或数字」按 Unicode 判断，
//   西里尔字母算字母；汉字、假名、谚文不算词的一部分。与星图术语的词不同，`-`、`'` 不连接两个词：
//   `gate-camp` 规范化成 `gate camp`。
// 同一个键出现多次时取先登记的（生成脚本已保证全表唯一，这里只为稳妥）。
//
// 扫描：
// 1. 字符键：从左到右，在每个位置试以这个字符开头的最长的键，匹配后跳到匹配的末尾。
// 2. 词键：在第 1 步没盖住的文字里切词，从每个词起试连续的 1～4 个词（两个词之间只隔空白才算连续），
//    最长的先试，匹配后跳到匹配的末尾。
// 3. 结果按出现的先后排列，互不重叠。
// 范围是原文的字节下标，可以直接切原文。
//
// 行话匹配只用于回复翻译的候选术语、正向翻译的钉词与译文的标色，不参与预警的解析、
// TranslationRules 的 skip_reason 与 render_terms（5.2 节末尾）。

//! 行话对照表的匹配。

use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

use super::glossary_data::{ENTRIES, GlossaryEntry};
use super::lexicon::is_cjk;

/// 词键至多看几个连续的词。
pub const MAX_GLOSSARY_WORDS: usize = 4;

impl GlossaryEntry {
    /// 某种语言（语言代码，如 `zh`）的写法；没有时为 None。
    pub fn name(&self, code: &str) -> Option<&'static str> {
        self.names
            .iter()
            .find(|(language, _)| *language == code)
            .map(|(_, name)| *name)
    }

    /// 作为译文时的写法：有这种语言的写法时取它，否则取英文写法（5.4 节第 3 步）。
    pub fn name_or_english(&self, code: &str) -> &'static str {
        self.name(code).unwrap_or(self.english)
    }
}

/// 文字里的一处行话。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlossaryMatch {
    /// 在原文里的字节范围。
    pub range: Range<usize>,
    /// 命中的词条。
    pub entry: &'static GlossaryEntry,
}

/// 是否为「词」里的字符：Unicode 的字母或数字，汉字、假名、谚文除外。
pub fn is_glossary_word_character(c: char) -> bool {
    c.is_alphanumeric() && !is_cjk(c)
}

/// 别名的匹配键（5.2 节）：含汉字、假名或谚文的原样；其余转小写、按字母或数字切词、用一个空格连接。
/// 词键切不出词时返回 None（这样的别名匹配不到任何文字）。生成脚本用同一个规则校验别名唯一。
pub fn alias_key(alias: &str) -> Option<String> {
    if alias.chars().any(is_cjk) {
        return (!alias.is_empty()).then(|| alias.to_owned());
    }
    // 切词：凡不是字母或数字的字符（空白、标点、连字符）都是分隔，空的段丢掉。
    let lower = alias.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !is_glossary_word_character(c))
        .filter(|word| !word.is_empty())
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// 行话匹配器：建一次索引，之后只读，可在任何线程使用。
#[derive(Debug, Default)]
pub struct GlossaryMatcher {
    /// 全部词条；键里存下标。
    entries: &'static [GlossaryEntry],
    /// 字符键（原样）→ 词条下标。
    character_keys: HashMap<String, usize>,
    /// 字符键的首字符 → 以它开头的字符键的长度（字符数），从长到短，扫描时只试存在的长度。
    character_key_lengths: HashMap<char, Vec<usize>>,
    /// 词键（小写的词用一个空格连接）→ 词条下标。
    word_keys: HashMap<String, usize>,
}

/// 文字里的一个词：字符下标的范围（左闭右开）与小写形式。
#[derive(Debug, Clone)]
struct Word {
    /// 起点。
    start: usize,
    /// 终点。
    end: usize,
    /// 小写形式。
    lower: String,
}

impl GlossaryMatcher {
    /// 用一组词条建索引。
    pub fn new(entries: &'static [GlossaryEntry]) -> Self {
        let mut matcher = Self {
            entries,
            ..Self::default()
        };
        // 词条按顺序登记，键里存词条的下标；匹配结果再按下标取回词条。
        for (index, entry) in entries.iter().enumerate() {
            for alias in entry.aliases {
                let Some(key) = alias_key(alias) else {
                    continue;
                };
                // 含汉字、假名或谚文的进字符键，其余进词键；重复的键留先登记的。
                let table = if alias.chars().any(is_cjk) {
                    &mut matcher.character_keys
                } else {
                    &mut matcher.word_keys
                };
                table.entry(key).or_insert(index);
            }
        }
        // 每个首字符只记存在的键长，从长到短。
        let mut lengths: HashMap<char, Vec<usize>> = HashMap::new();
        for key in matcher.character_keys.keys() {
            if let Some(first) = key.chars().next() {
                lengths.entry(first).or_default().push(key.chars().count());
            }
        }
        for list in lengths.values_mut() {
            list.sort_unstable_by(|a, b| b.cmp(a));
            list.dedup();
        }
        matcher.character_key_lengths = lengths;
        matcher
    }

    /// 用生成的全部词条（glossary_data::ENTRIES）建的匹配器，第一次用到时建立，之后共用。
    pub fn shared() -> &'static GlossaryMatcher {
        static SHARED: OnceLock<GlossaryMatcher> = OnceLock::new();
        SHARED.get_or_init(|| GlossaryMatcher::new(ENTRIES))
    }

    /// 文字里出现的行话，按位置排序，互不重叠。
    pub fn matches(&self, text: &str) -> Vec<GlossaryMatch> {
        if text.is_empty() || (self.character_keys.is_empty() && self.word_keys.is_empty()) {
            return Vec::new();
        }
        // 按字符扫描；covered 记下已被匹配盖住的字符，两步扫描的结果互不重叠。
        let chars: Vec<char> = text.chars().collect();
        // 字符下标 → 原文的字节下标，多一项是文字的长度。
        let offsets: Vec<usize> = text
            .char_indices()
            .map(|(offset, _)| offset)
            .chain(std::iter::once(text.len()))
            .collect();
        let mut covered = vec![false; chars.len()];
        // 每项是（起点，终点，词条下标），都是字符下标。
        let mut found: Vec<(usize, usize, usize)> = Vec::new();
        self.scan_character_keys(&chars, &mut covered, &mut found);
        self.scan_word_keys(&chars, &mut covered, &mut found);
        // 两步各自按位置找到，合起来再按起点排一次；范围互不重叠，起点各不相同。
        found.sort_by_key(|f| f.0);
        found
            .into_iter()
            .map(|(start, end, index)| GlossaryMatch {
                range: offsets[start]..offsets[end],
                entry: &self.entries[index],
            })
            .collect()
    }

    /// 扫描第 1 步：在每个位置试以这个字符开头的最长的字符键，匹配后跳到匹配的末尾。
    fn scan_character_keys(
        &self,
        chars: &[char],
        covered: &mut [bool],
        found: &mut Vec<(usize, usize, usize)>,
    ) {
        let mut index = 0;
        while index < chars.len() {
            // 没有以这个字符开头的键：直接看下一个字符。
            let Some(lengths) = self.character_key_lengths.get(&chars[index]) else {
                index += 1;
                continue;
            };
            // 从最长的键试起；第一个查得到的就是这个位置的匹配。
            let hit = lengths
                .iter()
                .filter(|&&length| index + length <= chars.len())
                .find_map(|&length| {
                    let key: String = chars[index..index + length].iter().collect();
                    self.character_keys.get(&key).map(|&entry| (length, entry))
                });
            // 命中后跳过整个键，后面的扫描不再用这段文字。
            match hit {
                Some((length, entry)) => {
                    found.push((index, index + length, entry));
                    covered[index..index + length].fill(true);
                    index += length;
                }
                None => index += 1,
            }
        }
    }

    /// 扫描第 2 步：在没被字符键盖住的文字里切词，从每个词起试连续的 1～4 个词，最长的先试。
    fn scan_word_keys(&self, chars: &[char], covered: &mut [bool], found: &mut Vec<(usize, usize, usize)>) {
        // 切词时跳过被字符键盖住的字符，词不会跨进已匹配的范围。
        let words = words(chars, covered);
        if words.is_empty() {
            return;
        }
        // linked[i]：第 i 个词与第 i+1 个词之间只有空白（且没被字符键盖住）。
        let linked: Vec<bool> = words
            .windows(2)
            .map(|pair| {
                (pair[0].end..pair[1].start)
                    .all(|position| !covered[position] && chars[position].is_whitespace())
            })
            .collect();
        let mut i = 0;
        while i < words.len() {
            // 从第 i 个词起，连续的词至多 4 个。
            let mut run = 1;
            while run < MAX_GLOSSARY_WORDS && i + run < words.len() && linked[i + run - 1] {
                run += 1;
            }
            // 从最长的组合试起：`covert cyno` 先于 `cyno`。
            let hit = (1..=run).rev().find_map(|count| {
                let key = words[i..i + count]
                    .iter()
                    .map(|w| w.lower.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                self.word_keys.get(&key).map(|&entry| (count, entry))
            });
            match hit {
                Some((count, entry)) => {
                    let (start, end) = (words[i].start, words[i + count - 1].end);
                    found.push((start, end, entry));
                    covered[start..end].fill(true);
                    i += count;
                }
                None => i += 1,
            }
        }
    }
}

/// 切词：连续的字母或数字（汉字、假名、谚文除外），被字符键盖住的位置不算。
fn words(chars: &[char], covered: &[bool]) -> Vec<Word> {
    let usable = |position: usize| !covered[position] && is_glossary_word_character(chars[position]);
    let mut words = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        // 词从第一个可用的字符开始，到第一个不可用的字符为止。
        if !usable(index) {
            index += 1;
            continue;
        }
        let mut end = index + 1;
        while end < chars.len() && usable(end) {
            end += 1;
        }
        words.push(Word {
            start: index,
            end,
            lower: chars[index..end].iter().collect::<String>().to_lowercase(),
        });
        index = end;
    }
    words
}
