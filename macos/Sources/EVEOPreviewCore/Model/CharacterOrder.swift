// SPDX-License-Identifier: GPL-3.0-or-later
//
// 角色列表的手动顺序（架构文档 5.2 节），Windows 版的对应实现是 eveo-core 的 model/character_order.rs。
// 顺序存在配置方案的 `characterOrder`：列出的角色按它排在前面，没列出的跟在后面，按名称排序。
// 名单里可能有「当前不认识」的名字（例如没有任何设置、又离线的角色）：不显示，但保留它的位置，
// 角色再上线时回到原来的地方。用例在 shared/fixtures/character-order，两端共用。
//
// 移动按「放到哪个角色前面」表达，不用下标：角色可能在拖动期间上线或下线，下标可能已经指向别的角色。

import Foundation

/// 角色列表手动顺序的计算。
public enum CharacterOrder {
    /// 把一个角色移到哪里。
    public enum Destination: Sendable, Equatable {
        /// 放到这个角色前面。
        case before(String)
        /// 放到最后。
        case end
    }

    /// 按手动顺序排列已知角色。
    ///
    /// `order` 里不在 `known` 的名字不出现在结果里，重复的名字只算第一次。
    /// - Parameters:
    ///   - known: 已知角色，已按名称排好且不重复。
    ///   - order: 配置里的 `characterOrder`。
    public static func arranged(known: [String], order: [String]) -> [String] {
        let knownSet = Set(known)
        return fullOrder(known: known, order: order).filter { knownSet.contains($0) }
    }

    /// 把 `name` 移到 `destination`，返回新的 `characterOrder`（包含全部已知角色与原来保留的名字）。
    ///
    /// 移到自己前面、或目标角色已经不存在时，原样返回 `order`，不会把「按名称排序」变成手动顺序。
    public static func moving(_ name: String, to destination: Destination, known: [String],
                              order: [String]) -> [String] {
        // 先去掉要移动的名字再找目标：目标是它自己时找不到，正好当作没有移动。
        var full = fullOrder(known: known, order: order).filter { $0 != name }
        switch destination {
        case .before(let anchor):
            guard let index = full.firstIndex(of: anchor) else { return order }
            full.insert(name, at: index)
        case .end:
            full.append(name)
        }
        return full
    }

    /// 把 `name` 在显示的列表里移动 `offset` 位（负数向上），越过两端时停在最前或最后。
    /// 「移到最前」「移到最后」用不小于列表长度的偏移表达。位置不变或角色不在列表里时原样返回 `order`。
    public static func stepping(_ name: String, by offset: Int, known: [String], order: [String]) -> [String] {
        let shown = arranged(known: known, order: order)
        guard let index = shown.firstIndex(of: name) else { return order }
        let target = min(max(index + offset, 0), shown.count - 1)
        if target == index { return order }
        // 向下移时目标位置的角色要让到上面，所以插在它的后一个角色前面；后面没有角色就是放到最后。
        let anchor = target > index ? target + 1 : target
        let destination: Destination = shown.indices.contains(anchor) ? .before(shown[anchor]) : .end
        return moving(name, to: destination, known: known, order: order)
    }

    /// 拖动时指针落在哪条缝上：0 是第一行上方，`count` 是最后一行下方。过了一行的中线就算到下一条缝。
    /// - Parameters:
    ///   - pointerY: 指针到列表顶端的距离。
    ///   - rowPitch: 相邻两行的间距。
    ///   - count: 行数。
    public static func insertionSlot(pointerY: Double, rowPitch: Double, count: Int) -> Int {
        // 行高还没量出来（或指针位置不是数）时没有可用的位置，按第一条缝处理。
        guard pointerY.isFinite, rowPitch.isFinite, rowPitch > 0 else { return 0 }
        // 先按浮点数夹取再转整数：极端的指针位置直接转整数会越界崩溃。
        return Int(min(max((pointerY / rowPitch + 0.5).rounded(.down), 0), Double(count)))
    }

    /// 在第 `slot` 条缝松手时，被拖的角色该放到哪里；`shown` 是拖动时显示的列表。
    /// 落在自己上方或下方的缝里等于没有移动，返回 nil。
    public static func destination(slot: Int, dragging name: String, shown: [String]) -> Destination? {
        guard let index = shown.firstIndex(of: name), slot != index, slot != index + 1 else { return nil }
        return shown.indices.contains(slot) ? .before(shown[slot]) : .end
    }

    /// 完整的顺序：`order` 去掉重复项，再接上没列出的已知角色（保持 `known` 里的先后）。
    private static func fullOrder(known: [String], order: [String]) -> [String] {
        var seen = Set<String>()
        return (order + known).filter { seen.insert($0).inserted }
    }
}
