// SPDX-License-Identifier: GPL-3.0-or-later
//
// 缩略图尺寸的共用规则，与 Windows 版 eveo-core 的 layout/size_sync.rs、eveo-ui/src/bind.rs 的 unify_sizes 一致。
//
// 一、「统一全部缩略图尺寸」（设置窗口「预览与布局」页的两个按钮）：
// - 按默认尺寸：清掉各角色记录里的宽高，缩略图回到 thumbnail.defaultSize。
// - 按活动客户端：各角色的宽高都抄活动客户端（高亮的那个）的记录。用户调好一个缩略图后，
//   切到它的客户端（或它本来就是活动的），一键让其余缩略图都跟它一样大。
// 两种都只改尺寸、不改位置，也不删记录：记录里还有位置。
// 二、「同步缩放」（thumbnail.syncResize）：缩放一个缩略图时，用 setAllThumbnailSizes 把其他角色也改成一样。
// 三、新窗口（没有布局记录的角色、登录界面）用多大：沿用当前窗口已调好的尺寸，都没调过才用默认尺寸。

/// 统一到哪个尺寸。
public enum ThumbnailSizeTarget: Sendable, Equatable {
    /// 全部改回默认尺寸。
    case defaultSize
    /// 全部改成这个角色的缩略图尺寸。
    case character(String)
}

extension Profile {
    /// 统一各角色缩略图的尺寸，位置不变。
    ///
    /// `.character` 的角色没单独调过大小（宽高为 nil）时，结果与改回默认尺寸相同；
    /// 配置里没有它的记录时什么也不改，免得误把全部缩略图改回默认尺寸。
    /// 抄的是配置里的逻辑尺寸，各缩略图按自己所在屏幕显示，不同屏幕上看起来一样大。
    public mutating func unifyThumbnailSizes(to target: ThumbnailSizeTarget) {
        let width: Double?
        let height: Double?
        switch target {
        case .defaultSize:
            (width, height) = (nil, nil)
        case .character(let name):
            // 没有来源记录：保持原样。
            guard let source = layouts[name] else { return }
            (width, height) = (source.width, source.height)
        }
        setAllThumbnailSizes(width: width, height: height)
    }

    /// 把全部角色（包括不在线的）记录里的宽高改成同一个值，位置不变；nil 表示回到默认尺寸。
    /// 没有记录的角色不会新建记录：它们第一次出现时由 `newThumbnailSize(clients:)` 决定尺寸。
    public mutating func setAllThumbnailSizes(width: Double?, height: Double?) {
        // 只改尺寸，键不变；遍历键的副本，边遍历边改字典的值是安全的。
        for name in Array(layouts.keys) {
            layouts[name]?.width = width
            layouts[name]?.height = height
        }
    }

    /// 写入一个角色的记录；`syncSizes` 为真时其他角色（包括不在线的）的宽高也改成一样。
    public mutating func setThumbnailLayout(_ layout: ThumbnailLayout, for name: String, syncSizes: Bool) {
        if syncSizes { setAllThumbnailSizes(width: layout.width, height: layout.height) }
        layouts[name] = layout
    }

    /// 新窗口沿用的尺寸；nil 表示用默认尺寸。
    ///
    /// 1. 有在线的角色已有布局记录时只看它们，否则（例如开的是第一个客户端）看全部记录。
    /// 2. 其中没有一个单独调过大小时返回 nil。
    /// 3. 调过的里面取出现最多的尺寸（四舍五入到整数后比较，手工拖出来的常差零点几）；
    ///    一样多时取角色名排在最前面的那个，结果不随客户端的顺序变化。
    public func newThumbnailSize(clients: [EVEClient]) -> ScreenSize? {
        let online = Set(clients.compactMap(\.characterName)).filter { layouts[$0] != nil }
        // 排序让「一样多时取靠前的」有确定的结果：Set 与 Dictionary 的遍历顺序每次运行都不同。
        // 按 UTF-8 比较，与 Rust 的字符串顺序相同。
        let names = (online.isEmpty ? Set(layouts.keys) : online).sorted { $0.utf8.lexicographicallyPrecedes($1.utf8) }
        // 每种尺寸一项：第一次出现时的精确值与出现次数，按第一次出现的先后排列。
        var groups: [(size: ScreenSize, count: Int)] = []
        for layout in names.compactMap({ layouts[$0] }) where layout.width != nil || layout.height != nil {
            let size = ScreenSize(width: layout.width ?? thumbnail.defaultSize.width,
                                  height: layout.height ?? thumbnail.defaultSize.height)
            let match = groups.firstIndex {
                $0.size.width.rounded() == size.width.rounded() && $0.size.height.rounded() == size.height.rounded()
            }
            if let match {
                groups[match].count += 1
            } else {
                groups.append((size, 1))
            }
        }
        // 只在严格更多时才换，一样多时留下先出现的。
        guard var best = groups.first else { return nil }
        for group in groups where group.count > best.count { best = group }
        return best.size
    }
}
