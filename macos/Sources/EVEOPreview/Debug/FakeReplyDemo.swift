// SPDX-License-Identifier: GPL-3.0-or-later
//
// 演示模式的回复翻译脚本（docs/design-reply-translation.md 10 节的手工验证之前，先在任何机器上走通界面）：
// 只在 EVEO_FAKE=1 时生效。环境变量 `EVEO_FAKE_REPLY=<一句话>` 时，启动 4 秒后依次：打开回复输入（编辑窗口出现）、
// 把这句话写进草稿、再过 1.5 秒提交；假传输 0.6 秒后返回固定的译文与核对行，按设置自动复制并收起编辑窗口。
// `EVEO_FAKE_REPLY_HOLD=1` 时停在写好草稿、还没提交的状态，便于截图编辑中的输入条。
// 脚本只调翻译控制器的公开接口，与用户点输入条、打字、按 Enter 走同一条路径；不发送任何键盘或鼠标事件。

import Foundation

/// 演示模式的回复翻译脚本。
@MainActor
enum FakeReplyDemo {
    /// 环境变量要求时开始脚本；不是演示模式或没有要求时什么都不做。
    static func startIfRequested(coordinator: AppCoordinator, isFake: Bool) {
        let environment = ProcessInfo.processInfo.environment
        guard isFake, let text = environment["EVEO_FAKE_REPLY"], !text.isEmpty else { return }
        let hold = environment["EVEO_FAKE_REPLY_HOLD"] == "1"
        Task { [weak coordinator] in
            // 等假客户端、活动角色与翻译浮窗都就绪。
            try? await Task.sleep(for: .seconds(4))
            guard let translation = coordinator?.chat.translation else { return }
            translation.beginReply(lineID: nil)
            try? await Task.sleep(for: .seconds(1))
            translation.replyDraftChanged(text)
            guard !hold else { return }
            try? await Task.sleep(for: .seconds(1.5))
            translation.submitReply()
        }
    }
}
