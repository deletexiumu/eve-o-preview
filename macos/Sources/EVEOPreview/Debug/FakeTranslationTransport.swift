// SPDX-License-Identifier: GPL-3.0-or-later
//
// 演示模式的模型传输（docs/macos/design-intel-translate.md 9.5 节）：不发真实请求，不联网。
// 0.6 秒后返回答复，每条译文是原文前面加〔译〕，原文语言按文字粗略判断（西里尔字母 ru、谚文 ko、假名 ja、
// 汉字 zh，其余 en），回复翻译的语言按钮因此有真实的语言可取。答复是 OpenAI 兼容格式；
// 请求的地址以 /messages 结尾（Anthropic 预设）时改用 Anthropic 的格式，演示模式选哪个预设都能看到译文。
// 从请求体的用户消息里取「消息：」后面的 JSON 数组；取不到时返回空数组，这一批按格式不对处理。
// 回复翻译的请求（用户消息里有「原文：」，docs/design-reply-translation.md 4.2 节）返回一个固定的
// {"text", "back"} 对象，译文里带几个常见术语，方便看标色与核对行。

import Foundation
import EVEOPreviewCore

/// 演示模式的模型传输。
final class FakeTranslationTransport: TranslationTransport {
    /// 模拟的往返耗时，单位是秒。
    static let delaySeconds = 0.6
    /// 译文的前缀。
    static let prefix = "〔译〕"

    /// 等 0.6 秒后给出答复；等待中被取消时返回 `network("cancelled")`。
    func send(_ request: TranslationHTTPRequest) async -> Result<TranslationHTTPResponse, TranslationTransportError> {
        try? await Task.sleep(for: .seconds(FakeTranslationTransport.delaySeconds))
        if Task.isCancelled { return .failure(.network("cancelled")) }
        let answer = FakeTranslationTransport.isReply(request.body)
            ? FakeTranslationTransport.replyAnswer
            : FakeTranslationTransport.answer(for: FakeTranslationTransport.messages(in: request.body))
        let isAnthropic = request.url.path.hasSuffix("/messages")
        let body: [String: Any] = isAnthropic
            ? ["stop_reason": "end_turn", "content": [["type": "text", "text": answer]]]
            : ["choices": [["message": ["role": "assistant", "content": answer], "finish_reason": "stop"]]]
        let data = (try? JSONSerialization.data(withJSONObject: body)) ?? Data()
        return .success(TranslationHTTPResponse(status: 200, headers: ["content-type": "application/json"], body: data))
    }

    /// 回复翻译的固定答复：译文与核对行。
    static let replyAnswer = #"{"text": "Jita gate camp, cyno up, dont undock o7", "back": "吉他门口有人蹲门，诱导开了，别出站 o7"}"#

    /// 请求体里用户消息的文字；取不到时为 nil。
    static func userMessage(in body: Data) -> String? {
        guard let object = (try? JSONSerialization.jsonObject(with: body)) as? [String: Any],
              let turns = object["messages"] as? [[String: Any]] else { return nil }
        return turns.last(where: { $0["role"] as? String == "user" })?["content"] as? String
    }

    /// 是否为回复翻译的请求：用户消息里有「原文：」一段。
    static func isReply(_ body: Data) -> Bool {
        userMessage(in: body)?.contains("原文：\n") == true
    }

    /// 请求体里用户消息中的各条（编号与正文）。
    static func messages(in body: Data) -> [(id: Int, text: String)] {
        guard let user = userMessage(in: body), let marker = user.range(of: "消息：\n") else { return [] }
        let json = Data(user[marker.upperBound...].utf8)
        guard let array = (try? JSONSerialization.jsonObject(with: json)) as? [[String: Any]] else { return [] }
        return array.compactMap { item in
            guard let id = item["id"] as? Int, let text = item["text"] as? String else { return nil }
            return (id, text)
        }
    }

    /// 模型的文字：每条一个对象，译文是原文加前缀。
    static func answer(for messages: [(id: Int, text: String)]) -> String {
        let items = messages.map {
            ["id": $0.id, "lang": language(of: $0.text), "text": prefix + $0.text] as [String: Any]
        }
        let data = (try? JSONSerialization.data(withJSONObject: items)) ?? Data("[]".utf8)
        return String(data: data, encoding: .utf8) ?? "[]"
    }

    /// 按文字粗略判断语言：只看第一个能分辨的字符。演示用，不追求准确。
    static func language(of text: String) -> String {
        for scalar in text.unicodeScalars {
            switch scalar.value {
            case 0x0400...0x04FF: return "ru"
            case 0xAC00...0xD7AF, 0x1100...0x11FF: return "ko"
            case 0x3040...0x30FF: return "ja"
            case 0x4E00...0x9FFF: return "zh"
            default: continue
            }
        }
        return "en"
    }
}
