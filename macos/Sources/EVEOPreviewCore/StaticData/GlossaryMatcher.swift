// SPDX-License-Identifier: GPL-3.0-or-later
//
// 行话的匹配（docs/design-reply-translation.md 5.2 节），对应 Windows 的 static_data/glossary.rs。
// 数据是 shared/lexicon/glossary.toml 生成的 GlossaryData.entries（5.1 节）；这里只建索引与扫描，是纯函数。
//
// 索引：每个词条的每个别名各建一个键。
// - 字符键：含汉字、假名或谚文的别名，原样作键（不转小写）。
// - 词键：其余别名。转小写，按「字母或数字」切成词，用一个空格连接。「字母或数字」按 Unicode 判断，
//   西里尔字母算字母；汉字、假名、谚文不算词的一部分。与星图术语的词不同，`-`、`'` 不连接两个词：
//   `gate-camp` 规范化成 `gate camp`。
// 同一个键出现多次时取先登记的（生成脚本已保证全表唯一，这里只为稳妥）。
//
// 扫描（下标按 Swift 的 Character，即字素计）：
// 1. 字符键：从左到右，在每个位置试以这个字符开头的最长的键，匹配后跳到匹配的末尾。
// 2. 词键：在第 1 步没盖住的文字里切词，从每个词起试连续的 1～4 个词（两个词之间只隔空白才算连续，
//    空白可以有多个），最长的先试，匹配后跳到匹配的末尾。
// 3. 结果按出现的先后排列，互不重叠。范围是原文的 String.Index，可以直接切原文。
//
// 行话匹配只用于回复翻译的候选术语、正向翻译的钉词与译文的标色，不参与预警的解析、
// TranslationRules.skipReason 与 renderTerms（5.2 节末尾）。

import Foundation

extension GlossaryEntry {
    /// 某种语言（语言代码，如 `zh`）的写法；没有时为 nil。
    public func name(_ code: String) -> String? {
        names[code]
    }

    /// 作为译文时的写法：有这种语言的写法时取它，否则取英文写法（5.4 节第 3 步）。
    public func nameOrEnglish(_ code: String) -> String {
        names[code] ?? english
    }
}

/// 文字里的一处行话。
public struct GlossaryMatch: Sendable, Equatable {
    /// 在原文里的范围。
    public var range: Range<String.Index>
    /// 命中的词条。
    public var entry: GlossaryEntry

    /// 用范围与词条建一处匹配。
    public init(range: Range<String.Index>, entry: GlossaryEntry) {
        self.range = range
        self.entry = entry
    }
}

/// 行话匹配器：建一次索引，之后只读，可在任何线程使用。
public struct GlossaryMatcher: Sendable {
    /// 词键至多看几个连续的词。
    public static let maxWords = 4

    /// 用生成的全部词条（GlossaryData.entries）建的匹配器，第一次用到时建立，之后共用。
    public static let shared = GlossaryMatcher(entries: GlossaryData.entries)

    /// 全部词条；键里存下标。
    private let entries: [GlossaryEntry]
    /// 字符键（原样）→ 词条下标。
    private let characterKeys: [String: Int]
    /// 字符键的首字符 → 以它开头的字符键的长度（字符数），从长到短，扫描时只试存在的长度。
    private let characterKeyLengths: [Character: [Int]]
    /// 词键（小写的词用一个空格连接）→ 词条下标。
    private let wordKeys: [String: Int]

    /// 文字里的一个词：字符下标的范围（左闭右开）与小写形式。
    private struct Word {
        /// 起点。
        var start: Int
        /// 终点。
        var end: Int
        /// 小写形式。
        var lower: String
    }

    /// 用一组词条建索引。词条按顺序登记，键里存词条的下标，重复的键留先登记的。
    public init(entries: [GlossaryEntry]) {
        self.entries = entries
        var characterKeys: [String: Int] = [:]
        var wordKeys: [String: Int] = [:]
        for (index, entry) in entries.enumerated() {
            for alias in entry.aliases {
                guard let key = GlossaryMatcher.aliasKey(alias) else { continue }
                // 含汉字、假名或谚文的进字符键，其余进词键。
                if alias.contains(where: IntelLexicon.isCJK) {
                    if characterKeys[key] == nil { characterKeys[key] = index }
                } else if wordKeys[key] == nil {
                    wordKeys[key] = index
                }
            }
        }
        // 每个首字符只记存在的键长，从长到短。
        var lengths: [Character: Set<Int>] = [:]
        for key in characterKeys.keys {
            guard let first = key.first else { continue }
            lengths[first, default: []].insert(key.count)
        }
        self.characterKeys = characterKeys
        self.wordKeys = wordKeys
        characterKeyLengths = lengths.mapValues { $0.sorted(by: >) }
    }

    /// 别名的匹配键（5.2 节）：含汉字、假名或谚文的原样；其余转小写、按字母或数字切词、用一个空格连接。
    /// 词键切不出词时返回 nil（这样的别名匹配不到任何文字）。生成脚本用同一个规则校验别名唯一。
    public static func aliasKey(_ alias: String) -> String? {
        if alias.contains(where: IntelLexicon.isCJK) {
            return alias.isEmpty ? nil : alias
        }
        // 切词：凡不是字母或数字的字符（空白、标点、连字符）都是分隔，空的段丢掉。
        let words = alias.lowercased().split { !isWordCharacter($0) }.map(String.init)
        return words.isEmpty ? nil : words.joined(separator: " ")
    }

    /// 是否为「词」里的字符：Unicode 的字母或数字，汉字、假名、谚文除外。
    public static func isWordCharacter(_ character: Character) -> Bool {
        IntelLexicon.isWordCharacter(character)
    }

    /// 文字里出现的行话，按位置排序，互不重叠。
    public func matches(in text: String) -> [GlossaryMatch] {
        guard !text.isEmpty, !(characterKeys.isEmpty && wordKeys.isEmpty) else { return [] }
        // 按字符扫描；covered 记下已被匹配盖住的字符，两步扫描的结果互不重叠。
        let characters = Array(text)
        // 字符下标 → 原文的 String.Index，多一项是文字的末尾。
        var offsets = Array(text.indices)
        offsets.append(text.endIndex)
        var covered = [Bool](repeating: false, count: characters.count)
        // 每项是（起点，终点，词条下标），都是字符下标。
        var found: [(start: Int, end: Int, entry: Int)] = []
        scanCharacterKeys(characters, covered: &covered, found: &found)
        scanWordKeys(characters, covered: &covered, found: &found)
        // 两步各自按位置找到，合起来再按起点排一次；范围互不重叠，起点各不相同。
        found.sort { $0.start < $1.start }
        return found.map { GlossaryMatch(range: offsets[$0.start]..<offsets[$0.end], entry: entries[$0.entry]) }
    }

    /// 扫描第 1 步：在每个位置试以这个字符开头的最长的字符键，匹配后跳到匹配的末尾。
    private func scanCharacterKeys(_ characters: [Character], covered: inout [Bool],
                                   found: inout [(start: Int, end: Int, entry: Int)]) {
        var index = 0
        while index < characters.count {
            // 没有以这个字符开头的键：直接看下一个字符。
            guard let lengths = characterKeyLengths[characters[index]] else {
                index += 1
                continue
            }
            // 从最长的键试起；第一个查得到的就是这个位置的匹配。
            var hit: (length: Int, entry: Int)?
            for length in lengths where index + length <= characters.count {
                if let entry = characterKeys[String(characters[index..<(index + length)])] {
                    hit = (length, entry)
                    break
                }
            }
            // 命中后跳过整个键，后面的扫描不再用这段文字。
            guard let hit else {
                index += 1
                continue
            }
            found.append((index, index + hit.length, hit.entry))
            for position in index..<(index + hit.length) { covered[position] = true }
            index += hit.length
        }
    }

    /// 扫描第 2 步：在没被字符键盖住的文字里切词，从每个词起试连续的 1～4 个词，最长的先试。
    private func scanWordKeys(_ characters: [Character], covered: inout [Bool],
                              found: inout [(start: Int, end: Int, entry: Int)]) {
        // 切词时跳过被字符键盖住的字符，词不会跨进已匹配的范围。
        let words = GlossaryMatcher.words(characters, covered: covered)
        guard !words.isEmpty else { return }
        // linked[i]：第 i 个词与第 i+1 个词之间只有空白（且没被字符键盖住）。
        let linked: [Bool] = zip(words, words.dropFirst()).map { pair in
            (pair.0.end..<pair.1.start).allSatisfy { !covered[$0] && characters[$0].isWhitespace }
        }
        var i = 0
        while i < words.count {
            // 从第 i 个词起，连续的词至多 4 个。
            var run = 1
            while run < GlossaryMatcher.maxWords, i + run < words.count, linked[i + run - 1] { run += 1 }
            // 从最长的组合试起：`covert cyno` 先于 `cyno`。
            var hit: (count: Int, entry: Int)?
            for count in stride(from: run, through: 1, by: -1) {
                let key = words[i..<(i + count)].map(\.lower).joined(separator: " ")
                if let entry = wordKeys[key] {
                    hit = (count, entry)
                    break
                }
            }
            guard let hit else {
                i += 1
                continue
            }
            let start = words[i].start
            let end = words[i + hit.count - 1].end
            found.append((start, end, hit.entry))
            for position in start..<end { covered[position] = true }
            i += hit.count
        }
    }

    /// 切词：连续的字母或数字（汉字、假名、谚文除外），被字符键盖住的位置不算。
    private static func words(_ characters: [Character], covered: [Bool]) -> [Word] {
        let usable = { (position: Int) in !covered[position] && isWordCharacter(characters[position]) }
        var words: [Word] = []
        var index = 0
        while index < characters.count {
            // 词从第一个可用的字符开始，到第一个不可用的字符为止。
            guard usable(index) else {
                index += 1
                continue
            }
            var end = index + 1
            while end < characters.count, usable(end) { end += 1 }
            words.append(Word(start: index, end: end, lower: String(characters[index..<end]).lowercased()))
            index = end
        }
        return words
    }
}
