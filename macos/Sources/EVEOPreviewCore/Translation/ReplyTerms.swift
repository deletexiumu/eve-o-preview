// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复翻译的候选术语、译文的标色与核对行的术语还原（docs/design-reply-translation.md 5.4 节、5.6 节、5.7 节），
// 对应 Windows 的 translation/reply/terms.rs。
//
// candidates：应用不替换原文，只把「原文里可能是术语的写法 → 它在回复语言里的写法」列给模型，由模型按上下文
// 决定是否采用（1 节 R5）。四步：
// 1. 星图术语（TermMatcher，经 TranslationRules.validMatches）：官方名按回复语言取（回复语言不是 AppLanguage
//    时取英文名）；情报用语 clear 写成 clr，noVisual 写成 nv。
// 2. 舰船短名（EVEStaticData.shortShipNames）：在第 1 步没占住的范围里，每个汉字位置试最长的短名。
// 3. 行话（GlossaryMatcher）：与前两步的范围不重叠的；写法是 names[回复语言]，没有时取英文写法。
// 4. 原文写法与译文写法不区分大小写相同的丢掉；原文写法不区分大小写相同的只留第一个。
// 顺序是第 1、2、3 步各自按出现的先后。没有星图数据时第 1、2 步为空。
//
// highlight：在译文里找每个候选的译文写法（至少 2 个字符），不区分大小写；写法不含汉字、假名、谚文时要求前后
// 都不紧挨字母或数字。全部范围按起点排序，起点相同时长的在前（再相同时候选靠前的在前），与前面重叠的
// 丢掉。命中的用候选的样式，其余是 translated；没有命中时整句是一段 translated。
//
// restore：核对行里候选的译文写法换回原文写法（5.7 节），找法与 highlight 相同（共用 targetHits）。
//
// 「字母或数字」按 Unicode 判断，但不把汉字、假名、谚文算进去（同 5.2 节切词的规则）：中文译文里的
// `去HED-GP了` 仍能标出 HED-GP。不区分大小写的比较逐个字符做简单的小写折叠；下标按 Swift 的 Character 计。

import Foundation

/// 候选术语与译文的标色。
public enum ReplyTerms {
    /// 标色时译文写法至少几个字符。
    public static let minHighlightCharacters = 2

    /// 原文里的候选术语（5.4 节）。`target` 是回复语言的代码。
    public static func candidates(text: String, data: EVEStaticData?, glossary: GlossaryMatcher,
                                  target: String) -> [ReplyTerm] {
        // 回复语言是界面支持的 8 种之一时，官方名取这种语言的译名；否则取英文名。
        let language = AppLanguage(rawValue: target)
        var terms: [ReplyTerm] = []
        // 前两步占住的范围，第 3 步不再用。
        var taken: [Range<String.Index>] = []
        if let data {
            // 第 1 步：星图术语。validMatches 去掉越界与重叠的匹配，顺序按出现的先后。
            for match in TranslationRules.validMatches(data.matcher.matches(in: text), in: text) {
                taken.append(match.range)
                terms.append(ReplyTerm(source: TranslationRules.sourceSpelling(of: match, in: text),
                                       target: officialName(match, language: language),
                                       style: style(of: match, data: data)))
            }
            // 第 2 步：舰船短名，只在第 1 步没占住的地方找；找到的也占住，第 3 步不再用。
            for (range, ship) in shortShipMatches(text, data: data, taken: taken) {
                terms.append(ReplyTerm(source: String(text[range]),
                                       target: language.map { ship.name(in: $0) } ?? ship.name, style: .ship))
                taken.append(range)
            }
        }
        // 第 3 步：行话。与前两步重叠的丢掉：官方名与短名更确定，行话只补它们没认出的部分。
        for hit in glossary.matches(in: text) where !taken.contains(where: { $0.overlaps(hit.range) }) {
            terms.append(ReplyTerm(source: String(text[hit.range]), target: hit.entry.nameOrEnglish(target),
                                   style: .slang))
        }
        // 第 4 步：去掉不用告诉模型的项与重复的原文写法。
        return deduplicated(terms)
    }

    /// 译文的分段（5.6 节）：命中候选的译文写法的范围用候选的样式，其余是 translated。
    public static func highlight(text: String, terms: [ReplyTerm]) -> [OverlaySpan] {
        let (hits, offsets) = targetHits(text: text, terms: terms)
        // cursor 是已输出到的字符下标：命中之间的空隙补成 translated。
        var spans: [OverlaySpan] = []
        var cursor = 0
        for hit in hits {
            if hit.start > cursor {
                spans.append(OverlaySpan(String(text[offsets[cursor]..<offsets[hit.start]]), .translated))
            }
            spans.append(OverlaySpan(String(text[offsets[hit.start]..<offsets[hit.end]]), terms[hit.term].style))
            cursor = hit.end
        }
        // 最后一处命中之后的文字；没有任何命中时整句（含空串）是一段 translated。offsets 的最后一项是文字末尾。
        if cursor < offsets.count - 1 || spans.isEmpty {
            spans.append(OverlaySpan(String(text[offsets[cursor]...]), .translated))
        }
        return spans
    }

    /// 核对行里的术语换回原文的写法（5.7 节）：模型把译文直译回来时，常把术语留成译文里的写法
    /// （如 `别走Jita`），这里按与 `highlight` 相同的规则找出候选的译文写法，换成候选的原文写法（`别走吉他`）。
    /// 原文写法为空的候选不换；没有命中时原样返回。
    public static func restore(text: String, terms: [ReplyTerm]) -> String {
        let (hits, offsets) = targetHits(text: text, terms: terms)
        var restored = ""
        var cursor = 0
        for hit in hits {
            // 命中之前的文字原样保留。
            restored += text[offsets[cursor]..<offsets[hit.start]]
            let source = terms[hit.term].source
            // 没有原文写法时保留核对行里原来的文字。
            restored += source.isEmpty ? String(text[offsets[hit.start]..<offsets[hit.end]]) : source
            cursor = hit.end
        }
        restored += text[offsets[cursor]...]
        return restored
    }

    /// 候选的译文写法在 text 里出现的位置（5.6 节的规则），按起点排好、互不重叠。
    /// `hits` 的每项是（起点，终点，候选的下标），都是字符下标；`offsets` 把字符下标换成 String.Index，
    /// 多一项是文字的末尾。对应 Windows 的 target_hits。
    static func targetHits(text: String, terms: [ReplyTerm])
        -> (hits: [(start: Int, end: Int, term: Int)], offsets: [String.Index]) {
        let characters = Array(text)
        var offsets = Array(text.indices)
        offsets.append(text.endIndex)
        var hits: [(start: Int, end: Int, term: Int)] = []
        for (index, term) in terms.enumerated() {
            // 1 个字符的写法（如单个字母）太容易误中，不算。
            let needle = Array(term.target)
            guard needle.count >= minHighlightCharacters else { continue }
            // 写法里没有汉字、假名、谚文时看词的边界，免得 `nv` 标进 `envoy` 里。
            let needsBoundary = !needle.contains(where: IntelLexicon.isCJK)
            // 找全部出现的位置：每个字符位置都试一次，重叠的命中留到排序后再挑。
            for start in characters.indices {
                guard let end = match(characters, at: start, needle: needle) else { continue }
                if needsBoundary && !isAtBoundary(characters, start: start, end: end) { continue }
                hits.append((start, end, index))
            }
        }
        // 按起点排序，起点相同时长的在前，再相同时候选靠前的在前；与前面留下的重叠的丢掉。
        hits.sort { lhs, rhs in
            if lhs.start != rhs.start { return lhs.start < rhs.start }
            if lhs.end != rhs.end { return lhs.end > rhs.end }
            return lhs.term < rhs.term
        }
        var cursor = 0
        hits = hits.filter { hit in
            // 起点落在前一处命中里：与前面重叠，丢掉。
            guard hit.start >= cursor else { return false }
            cursor = hit.end
            return true
        }
        return (hits, offsets)
    }

    /// 不区分大小写地比较两个字符串：先转大写再转小写（简单的大小写折叠），与 Windows 的 eq_ignore_case 相同。
    static func equalIgnoringCase(_ lhs: String, _ rhs: String) -> Bool {
        lhs == rhs || lhs.uppercased().lowercased() == rhs.uppercased().lowercased()
    }

    // MARK: - 候选术语

    /// 第 1 步的译文写法：情报用语是固定的缩写；其余按回复语言取名称，回复语言不是 AppLanguage 时取英文名。
    private static func officialName(_ match: TermMatch, language: AppLanguage?) -> String {
        switch match.kind {
        case .intelWord(.clear): return "clr"
        case .intelWord(.noVisual): return "nv"
        default: return language.map { match.name(in: $0) } ?? match.english
        }
    }

    /// 第 1 步的样式（5.4 节）：舰船与舰船分组是 ship；星系按安全等级（规则同预警的显示）；星域是 systemUnknown；
    /// 情报用语取同名的样式。
    private static func style(of match: TermMatch, data: EVEStaticData) -> OverlaySpanStyle {
        switch match.kind {
        case .ship, .shipGroup: return .ship
        case .system(let id):
            // 星系的样式与预警浮窗相同：借用预警的 systemSpan，只取它的样式，语言不影响样式。
            return data.system(id: id).map { IntelPresenter.systemSpan($0, language: .en).style } ?? .systemUnknown
        case .region: return .systemUnknown
        case .intelWord(.clear): return .clear
        case .intelWord(.noVisual): return .noVisual
        }
    }

    /// 第 2 步：在没被占住的范围里，每个汉字（含假名、谚文）位置试最长的舰船短名，匹配后跳到匹配的末尾。
    private static func shortShipMatches(_ text: String, data: EVEStaticData,
                                         taken: [Range<String.Index>]) -> [(Range<String.Index>, ShipName)] {
        // 最长的短名有几个字：每个位置至多试这么长。没有短名（数据里没有中文名）时什么都找不到。
        guard let longest = data.shortShipNames.keys.map(\.count).max() else { return [] }
        let characters = Array(text)
        var offsets = Array(text.indices)
        offsets.append(text.endIndex)
        // 这个字符是否没被第 1 步占住（按字符的起点判断，范围的边界都在字符边界上）。
        let free = { (index: Int) in !taken.contains { $0.contains(offsets[index]) } }
        var found: [(Range<String.Index>, ShipName)] = []
        var index = 0
        while index < characters.count {
            // 短名都是中文，只从汉字的位置开始试；被占住的位置跳过。
            guard IntelLexicon.isCJK(characters[index]), free(index) else {
                index += 1
                continue
            }
            // 从最长的可能长度试起（短名至少 2 个字）；短名整个都要落在没被占住的范围里。
            var hit: (length: Int, ship: ShipName)?
            let maxLength = min(longest, characters.count - index)
            if maxLength >= 2 {
                for length in stride(from: maxLength, through: 2, by: -1)
                where (index..<(index + length)).allSatisfy(free) {
                    if let ship = data.shortShip(named: String(characters[index..<(index + length)])) {
                        hit = (length, ship)
                        break
                    }
                }
            }
            // 命中后跳过整个短名，结果互不重叠；没命中时看下一个字。
            guard let hit else {
                index += 1
                continue
            }
            found.append((offsets[index]..<offsets[index + hit.length], hit.ship))
            index += hit.length
        }
        return found
    }

    /// 第 4 步：原文写法与译文写法不区分大小写相同的丢掉；原文写法不区分大小写相同的只留第一个。
    private static func deduplicated(_ terms: [ReplyTerm]) -> [ReplyTerm] {
        var result: [ReplyTerm] = []
        for term in terms {
            // 写法不变的术语（如英文回复里的 Jita）告诉模型也没用，只占提示词的长度。
            if equalIgnoringCase(term.source, term.target) { continue }
            // 同一个写法在原文里出现多次（或几步都认出了它）只列一次，留先出现的那一步的结果。
            if result.contains(where: { equalIgnoringCase($0.source, term.source) }) { continue }
            result.append(term)
        }
        return result
    }

    // MARK: - 标色

    /// 译文从字符下标 start 起是否是 needle（逐个字符不区分大小写）；是时返回匹配的终点（字符下标）。
    private static func match(_ characters: [Character], at start: Int, needle: [Character]) -> Int? {
        let end = start + needle.count
        guard end <= characters.count else { return nil }
        for (offset, wanted) in needle.enumerated() {
            let actual = characters[start + offset]
            if actual != wanted && actual.lowercased() != wanted.lowercased() { return nil }
        }
        return end
    }

    /// 范围 start..<end（字符下标）前后是否都不紧挨字母或数字（汉字、假名、谚文不算）。
    private static func isAtBoundary(_ characters: [Character], start: Int, end: Int) -> Bool {
        // 前一个字符：范围在开头时没有，算边界；后一个字符：范围在末尾时没有，算边界。
        let before = start > 0 && GlossaryMatcher.isWordCharacter(characters[start - 1])
        let after = end < characters.count && GlossaryMatcher.isWordCharacter(characters[end])
        return !before && !after
    }
}
