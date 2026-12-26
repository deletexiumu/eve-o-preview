// SPDX-License-Identifier: GPL-3.0-or-later
//
// 画面内容的指纹，用来数客户端真正画了几帧（docs/design-fps-limit.md 4.2 节）。
// 捕获流每次合成都会交出一帧 `.complete`，客户端没有画新画面时也一样：2026-12-26 实测把客户端的运行时间
// 限到约 6%，GPU 占用从 18.7% 降到 0.6%，每秒仍有 55～58 个 `.complete`。所以要比较内容才知道画面有没有变。

import IOSurface

/// 画面内容的指纹。
enum SurfaceFingerprint {
    /// 每隔几行读一行。游戏画面的变化遍布全图，隔行读足够分辨，开销减半。
    static let rowStride = 2

    /// 算一帧的指纹。同样的画面指纹相同；锁不住画面时返回 nil。
    static func value(of surface: IOSurfaceRef) -> UInt64? {
        // 只读锁：不会让系统以为画面被改过。
        guard IOSurfaceLock(surface, .readOnly, nil) == kIOReturnSuccess else { return nil }
        defer { IOSurfaceUnlock(surface, .readOnly, nil) }
        return value(base: IOSurfaceGetBaseAddress(surface),
                     rowBytes: IOSurfaceGetWidth(surface) * IOSurfaceGetBytesPerElement(surface),
                     bytesPerRow: IOSurfaceGetBytesPerRow(surface), height: IOSurfaceGetHeight(surface))
    }

    /// 对一块像素算指纹。每行只读有像素的部分：行尾的对齐填充内容不确定，读进来会把同样的画面当成不同的。
    static func value(base: UnsafeRawPointer, rowBytes: Int, bytesPerRow: Int, height: Int) -> UInt64 {
        // FNV-1a 的初值与乘数，按 8 字节一组处理。只用来判断是否相同，不需要抗碰撞。
        var hash: UInt64 = 0xcbf2_9ce4_8422_2325
        let words = rowBytes / MemoryLayout<UInt64>.size
        for row in stride(from: 0, to: height, by: rowStride) {
            let line = base + row * bytesPerRow
            for word in 0..<words {
                hash = (hash ^ line.loadUnaligned(fromByteOffset: word * 8, as: UInt64.self)) &* 0x100_0000_01b3
            }
        }
        return hash
    }
}
