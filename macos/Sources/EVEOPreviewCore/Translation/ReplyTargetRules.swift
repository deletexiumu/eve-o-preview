// SPDX-License-Identifier: GPL-3.0-or-later
//
// 回复语言的规则（docs/design-reply-translation.md 3 节、2 节），对应 Windows 的 translation/reply/target.rs：
// - normalize：语言代码的规范化。去首尾空白、转小写，取第一个 `-` 或 `_` 之前的部分；
//   结果是 2 或 3 个 ASCII 小写字母时有效。`zh-CN`、`ZH_tw` 都得到 `zh`。
// - displayName：写进提示词与菜单的语言名，16 种有自称，其余是代码的大写。前 8 种与正向翻译的
//   TranslationPrompt.languageName 相同。
// - chipLabel：语言按钮的文字，`→ ` 加代码的大写。
// - channelKey：`reply.targets` 的键。翻译频道恰好 1 个时按这个频道，否则是 `*`。
// - resolve：按顺序取第一个成立的：回复的那条消息的语言、用户手动选的语言、最近消息里最多的语言、英文。

import Foundation

/// 回复语言的代码、名称、频道键与自动选择。
public enum ReplyTargetRules {
    /// 自动取语言时看最近几条消息（3.2 节第 3 条）。
    public static let recentLimit = 20
    /// 什么都取不到时的回复语言。
    public static let fallback = "en"
    /// 翻译频道不是恰好 1 个时的频道键。
    public static let anyChannelKey = "*"
    /// 语言菜单里列出的 8 种语言，按 7.4 节的顺序。
    public static let menuLanguages: [AppLanguage] = [.en, .ru, .zh, .ja, .ko, .fr, .de, .es]

    /// 界面 8 种语言以外、有自称的语言（3.1 节的表）。
    private static let extraNames: [String: String] = [
        "pt": "Português", "it": "Italiano", "pl": "Polski", "uk": "Українська",
        "tr": "Türkçe", "nl": "Nederlands", "cs": "Čeština", "sv": "Svenska",
    ]

    /// 语言代码的规范化（3.1 节）：去首尾空白、转小写，取第一个 `-` 或 `_` 之前的部分；
    /// 是 2 或 3 个 ASCII 小写字母时返回它，否则返回 nil。
    public static func normalize(_ code: String?) -> String? {
        guard let code else { return nil }
        let lowered = code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        // 只取第一段：`-zh` 的第一段是空串，结果是 nil。
        let primary = String(lowered.prefix { $0 != "-" && $0 != "_" })
        let scalars = primary.unicodeScalars
        guard (2...3).contains(scalars.count), scalars.allSatisfy({ ("a"..."z").contains($0) }) else { return nil }
        return primary
    }

    /// 语言名，写进提示词与菜单（3.1 节）：表里的 16 种是语言的自称，其余返回代码的大写（如 `FI`）。
    public static func displayName(_ code: String) -> String {
        if let language = AppLanguage(rawValue: code) { return TranslationPrompt.languageName(language) }
        return extraNames[code] ?? code.uppercased()
    }

    /// 语言按钮的文字：`→ ` 加代码的大写，如 `→ RU`。
    public static func chipLabel(_ code: String) -> String {
        "→ " + code.uppercased()
    }

    /// 频道键（2 节）：翻译频道恰好 1 个时，`id` 非空取 `id` 的小写，否则取 `name:` 加名字去首尾空白后的小写；
    /// 0 个或多于 1 个时是 `*`。
    public static func channelKey(channels: [ChannelRef]) -> String {
        guard channels.count == 1, let channel = channels.first else { return anyChannelKey }
        if let id = channel.id, !id.isEmpty { return id.lowercased() }
        return "name:" + channel.name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    }

    /// 取回复语言（3.2 节），按顺序取第一个成立的：
    /// 1. `replyTo`（用户对着某条消息选了「回复这一条…」，那条消息的原文语言）规范化后有值且不等于 `source`。
    /// 2. `override`（`reply.targets[频道键]`）规范化后有值。不排除与 `source` 相同的值：用户手动选的照办。
    /// 3. `recent` 里最多的语言。`recent` 是活动角色在翻译缓冲里阶段是 done 的消息的原文语言代码，旧的在前，
    ///    由调用方按阶段挑好；这里只算规范化后有值、不等于 `source` 的，取其中最后 20 条，数量最多的胜出，
    ///    数量相同时取最后出现得更晚的。
    /// 4. `en`。
    ///
    /// `source` 是源语言的代码（AppLanguage 的原始值）。
    public static func resolve(source: String, replyTo: String?, override: String?, recent: [String]) -> String {
        if let code = normalize(replyTo), code != source { return code }
        if let code = normalize(override) { return code }
        return mostFrequent(source: source, recent: recent) ?? fallback
    }

    /// 3.2 节第 3 条：最近 20 条有效代码里数量最多的；并列时取最后一次出现更晚的。没有有效代码时为 nil。
    private static func mostFrequent(source: String, recent: [String]) -> String? {
        let valid = recent.compactMap { normalize($0) }.filter { $0 != source }
        let window = valid.suffix(recentLimit)
        // 代码 → （数量，最后一次出现的位置）。
        var tally: [String: (count: Int, last: Int)] = [:]
        for (position, code) in window.enumerated() {
            tally[code, default: (0, position)].count += 1
            tally[code]?.last = position
        }
        // 数量大的胜出，数量相同时位置大的（出现得更晚的）胜出；位置互不相同，结果唯一。
        return tally.max { lhs, rhs in
            lhs.value.count != rhs.value.count ? lhs.value.count < rhs.value.count : lhs.value.last < rhs.value.last
        }?.key
    }
}
