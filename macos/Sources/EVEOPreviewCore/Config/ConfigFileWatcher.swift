// SPDX-License-Identifier: GPL-3.0-or-later
//
// 后台看配置文件有没有被别的程序改过（docs/design-config-location.md 第 4 节），对应 Windows 版的 config_watch。
// 每秒看一次修改时间与大小：变了且连续两次相同（编辑器写完了）时读出内容，连同读之前的写盘计数交给主线程。
// 主线程每次写盘都让计数加一，收到时计数已变的内容丢弃：那可能是应用自己写新内容之前的旧文件。
// 用轮询而不用 FSEvents：网络盘不发通知，而一个小文件每秒看一次几乎没有开销。

import Foundation

/// 后台读到的一份内容。
public struct ConfigFileChange: Sendable, Equatable {
    /// 读之前的写盘计数。
    public let writes: UInt64
    /// 文件的内容。
    public let data: Data
}

/// 两次之间记住的东西；每次 `step` 看一次文件。
struct ConfigFileProbe {
    /// 文件的修改时间与大小。
    private struct Signature: Equatable {
        var modified: Date
        var size: Int
    }

    /// 上一次看到的。
    private var seen: Signature?
    /// 已经送出内容的那一次。
    private var sent: Signature?

    /// 看一次；文件变了且已经稳定时读出内容。文件不在或读不了时什么也不送，下一次再看。
    mutating func step(_ url: URL, writes: ConfigWriteCounter) -> ConfigFileChange? {
        let current = Self.signature(url)
        let isStable = seen == current
        seen = current
        guard let current else {
            // 文件没了：再出现时即使时间与大小都相同也重新送一次。
            sent = nil
            return nil
        }
        guard isStable, sent != current else { return nil }
        // 先取计数再读：读的过程中主线程写了盘时，这份内容作废。
        let count = writes.value
        // 读失败时不记为已送出，下一次再读。
        guard let data = try? Data(contentsOf: url) else { return nil }
        sent = current
        return ConfigFileChange(writes: count, data: data)
    }

    /// 读文件的修改时间与大小；不存在、读不到或不是文件时为 nil。
    /// 用 FileManager 而不用 URL 的 resourceValues：后者会缓存，看不到变化。
    private static func signature(_ url: URL) -> Signature? {
        // 解开符号链接：attributesOfItem 看的是链接本身，用户把配置链接到别处时会看不到变化。
        let path = url.resolvingSymlinksInPath().path
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: path),
              attributes[.type] as? FileAttributeType == .typeRegular,
              let modified = attributes[.modificationDate] as? Date,
              let size = attributes[.size] as? Int else { return nil }
        return Signature(modified: modified, size: size)
    }
}

/// 看着一个文件。释放它就停止。只有一个不变的属性，定时器的方法可以在任何线程上调用，所以可以跨线程传。
public final class ConfigFileWatcher: @unchecked Sendable {
    /// 定时器，在自己的串行队列上触发。
    private let timer: any DispatchSourceTimer

    /// 开始看 `url`。`writes` 是主线程的写盘计数，`onChange` 在后台队列上调用。
    ///
    /// 文件的现状也会送一次：读配置与开始看之间的改动不会漏，内容没变时由主线程忽略。
    public init(url: URL, writes: ConfigWriteCounter, interval: TimeInterval = 1,
                onChange: @escaping @Sendable (ConfigFileChange) -> Void) {
        let queue = DispatchQueue(label: "eveo.config-watch", qos: .utility)
        let timer = DispatchSource.makeTimerSource(queue: queue)
        // 处理闭包只在这个串行队列上运行，probe 不会被同时访问。
        nonisolated(unsafe) var probe = ConfigFileProbe()
        timer.setEventHandler {
            if let change = probe.step(url, writes: writes) { onChange(change) }
        }
        timer.schedule(deadline: .now() + interval, repeating: interval, leeway: .milliseconds(200))
        timer.resume()
        self.timer = timer
    }

    deinit { timer.cancel() }
}
