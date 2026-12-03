// SPDX-License-Identifier: GPL-3.0-or-later
//
// 行话匹配与舰船短名的用例（docs/design-reply-translation.md 5.1～5.3 节）。行话用手写的小词表，规则与生成的
// 全表无关；另核对生成的全表能建索引、每个别名都认得出自己。短名用 tests/mod.rs 的夹具与手写的几艘船。

use super::{NAGA_SHIP, RIFTER, data, file};
use crate::static_data::EveStaticData;
use crate::static_data::glossary::{GlossaryMatcher, alias_key, is_glossary_word_character};
use crate::static_data::glossary_data::{ENTRIES, GlossaryEntry};
use crate::static_data::lexicon::is_cjk;

/// 手写的小词表：字符键与词键、多词与单词、西里尔字母。
static ENTRIES_SMALL: [GlossaryEntry; 4] = [
    GlossaryEntry {
        id: "cyno",
        english: "cyno",
        names: &[("ru", "цино"), ("zh", "诱导")],
        aliases: &["诱导", "诱导力场", "cyno", "cynosural field", "цино"],
    },
    GlossaryEntry {
        id: "covert-cyno",
        english: "covert cyno",
        names: &[("zh", "隐秘诱导")],
        aliases: &["隐秘诱导", "covert cyno"],
    },
    GlossaryEntry {
        id: "gate-camp",
        english: "gate camp",
        names: &[("zh", "蹲门")],
        aliases: &["蹲门", "gate camp", "gate camps", "gatecamp", "кемп"],
    },
    GlossaryEntry {
        id: "four",
        english: "four words",
        names: &[],
        aliases: &["one two three four", "one two three four five"],
    },
];

/// 小词表的匹配器。
fn small() -> GlossaryMatcher {
    GlossaryMatcher::new(&ENTRIES_SMALL)
}

/// 文字里的匹配写成 `词条 id:原文里的写法`，断言写起来短，失败时也容易看。
fn hits(matcher: &GlossaryMatcher, text: &str) -> Vec<String> {
    matcher
        .matches(text)
        .into_iter()
        .map(|hit| format!("{}:{}", hit.entry.id, &text[hit.range]))
        .collect()
}

/// 规范化：字符键原样；词键转小写、按字母或数字切词、用一个空格连接；切不出词时为 None。
#[test]
fn alias_keys() {
    // 含汉字的别名原样作键。
    assert_eq!(alias_key("诱导力场").as_deref(), Some("诱导力场"));
    // 连字符与多个空白都是分隔，结果用一个空格连接，转小写。
    assert_eq!(alias_key("Gate-Camp").as_deref(), Some("gate camp"));
    let spaced = alias_key("  Cynosural   FIELD ");
    assert_eq!(spaced.as_deref(), Some("cynosural field"));
    // 西里尔字母也转小写。
    assert_eq!(alias_key("КЕМП").as_deref(), Some("кемп"));
    // 只有标点或为空：切不出词。
    assert_eq!(alias_key("--"), None);
    assert_eq!(alias_key(""), None);
    // 汉字、假名、谚文不算词的一部分；西里尔字母与数字算。
    assert!(!is_glossary_word_character('诱'));
    assert!(is_glossary_word_character('ц') && is_glossary_word_character('7'));
}

/// 词条的写法：有这种语言的写法时取它，否则取英文写法。
#[test]
fn entry_names() {
    let cyno = &ENTRIES_SMALL[0];
    // name 只查 names 表，没有时是 None。
    assert_eq!(cyno.name("zh"), Some("诱导"));
    assert_eq!(cyno.name("ja"), None);
    // name_or_english 没有时退回英文写法（候选术语的第 3 步）。
    assert_eq!(cyno.name_or_english("ru"), "цино");
    assert_eq!(cyno.name_or_english("de"), "cyno");
}

/// 字符键取最长的；词键不区分大小写，词之间只隔空白才算连续。
#[test]
fn character_and_word_keys() {
    let matcher = small();
    // 「隐秘诱导」比「诱导」长，先试；「诱导力场」同理。
    let cjk = hits(&matcher, "隐秘诱导开了，诱导力场在门口");
    assert_eq!(cjk, ["covert-cyno:隐秘诱导", "cyno:诱导力场"]);
    // 词之间的空白可以有多个、可以是制表符；连字符隔开的不算连续。
    let spaced = hits(&matcher, "GATE \t Camps ahead, gate-camp");
    assert_eq!(spaced, ["gate-camp:GATE \t Camps"]);
    // 两个词的别名先于一个词的别名。
    let longest = hits(&matcher, "Covert Cyno and cynosural field");
    assert_eq!(longest, ["covert-cyno:Covert Cyno", "cyno:cynosural field"]);
    // 词的边界：cynosure 里不认 cyno。
    assert!(hits(&matcher, "cynosure").is_empty());
}

/// 西里尔字母按字母切词，不区分大小写；汉字把词隔开。
#[test]
fn cyrillic_and_cjk_boundaries() {
    let matcher = small();
    // 「Кемп」的首字母大写，仍认作 кемп。
    assert_eq!(hits(&matcher, "Кемп на гейте"), ["gate-camp:Кемп"]);
    // cyno 紧挨汉字：汉字不是词的一部分，cyno 仍是一个完整的词。
    assert_eq!(hits(&matcher, "有cyno诱导"), ["cyno:cyno", "cyno:诱导"]);
}

/// 词键至多看连续的 4 个词：5 个词的别名永远匹配不到，4 个词的可以。
#[test]
fn at_most_four_words() {
    let matcher = small();
    // 5 个词的别名查不到，退到 4 个词的。
    let found = hits(&matcher, "one two three four five");
    assert_eq!(found, ["four:one two three four"]);
}

/// 空文字与空词表没有匹配。
#[test]
fn empty_inputs() {
    assert!(small().matches("").is_empty());
    // Default 的匹配器没有任何键（正向翻译的测试用它表示「没有行话」）。
    assert!(GlossaryMatcher::default().matches("cyno").is_empty());
}

/// 生成的全表：每个别名单独出现时都认作自己的词条，且整段都是匹配（规范化后全表唯一）。
#[test]
fn generated_table_recognizes_every_alias() {
    assert!(!ENTRIES.is_empty());
    let matcher = GlossaryMatcher::shared();
    for entry in ENTRIES {
        assert!(
            !entry.english.is_empty() && !entry.aliases.is_empty(),
            "{}",
            entry.id
        );
        for alias in entry.aliases {
            let found = matcher.matches(alias);
            assert_eq!(found.len(), 1, "{} 的别名 {alias}", entry.id);
            assert_eq!(found[0].entry.id, entry.id, "{alias}");
            assert_eq!(found[0].range, 0..alias.len(), "{alias}");
            // 字符键至少 2 个字符（生成脚本的校验）。
            if alias.chars().any(is_cjk) {
                assert!(alias.chars().count() >= 2, "{alias}");
            }
        }
    }
}

/// 舰船短名：以「级」结尾、去掉后至少 2 个字符的中文名；不收舰船分组与带后缀的名称。
#[test]
fn short_ship_names_from_fixture() {
    let data = data();
    assert_eq!(data.short_ship_names().get("娜迦"), Some(&NAGA_SHIP));
    assert_eq!(data.short_ship("裂谷").map(|s| s.id), Some(RIFTER));
    // 「娜迦级海军型」不以「级」结尾；分组「拦截舰」不是舰船。
    assert!(!data.short_ship_names().contains_key("娜迦级海军"));
    assert!(data.short_ship("拦截舰").is_none());
    assert!(data.short_ship("娜迦级").is_none());
}

/// 短名对应多艘时取 ID 小的；去掉「级」后不足 2 个字符的不收。
#[test]
fn short_ship_name_conflicts() {
    let mut file = file();
    let ship = |id: i64, zh: &str| {
        serde_json::from_value(
            serde_json::json!({"i": id, "g": 25, "n": format!("Ship {id}"), "l": {"zh": zh}}),
        )
        .expect("合法的舰船记录")
    };
    file.ships.push(ship(900_002, "测试船级"));
    file.ships.push(ship(900_001, "测试船级"));
    file.ships.push(ship(900_003, "短级"));
    let data = EveStaticData::from_file(file).expect("夹具能解码");
    assert_eq!(data.short_ship_names().get("测试船"), Some(&900_001));
    assert!(!data.short_ship_names().contains_key("短"));
}
