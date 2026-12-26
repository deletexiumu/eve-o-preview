// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「同步缩放」（thumbnail.syncResize），与 Windows 版 eveo-app-core 的 coordinator/sync_resize.rs 对应：
// 拖动边缘缩放一个角色缩略图时，其他缩略图实时变成同样大小，位置不变；松手时一起写进配置。
//
// 拖动中不改配置也不重新规划：用改过尺寸的配置方案副本算出其他缩略图松手后的 frame，直接移动面板。
// 所以捕获流不会在拖动中反复按新尺寸重建，松手后才换一次（与正在拖的那个相同）。
// 跟着动的窗口记进 session.interactingWindows，拖动中的重算（每秒的轮询等）就不会把它们改回去；
// 拖动以任何方式结束后，下一次重算把它们从那里去掉，再按配置摆放。

import EVEOPreviewCore

/// 进行中的同步缩放。
struct SyncResizeState {
    /// 用户正在拖的缩略图。
    var source: WindowID
    /// 跟着改了大小的其他缩略图。
    var followers: Set<WindowID>
}

extension AppCoordinator {
    /// 尺寸相差不到这么多点时视为相同：判断一次拖动有没有改尺寸，以及改后的尺寸是不是默认尺寸。
    private static let sizeTolerance = 0.5

    /// 拖动中：`frame` 是正在拖的缩略图当前的位置。打开了同步缩放且改了尺寸时，让其他可见的缩略图跟上。
    ///
    /// 只移动没缩放时什么也不做。先放大又拖回原来大小时，已经跟着动过的面板要一起回到原来大小，
    /// 所以有 `syncResize` 时尺寸没变也要算一次。
    func dragMoved(_ id: WindowID, frame: ScreenRect) {
        guard profile.thumbnail.syncResize, session.interactingWindows.contains(id),
              let name = registry.client(withID: id)?.characterName else { return }
        let resized = isResized(id, frame: frame)
        guard resized || syncResize != nil else { return }
        var preview = profile
        if resized { preview.setThumbnailLayout(draggedLayout(frame), for: name, syncSizes: true) }
        // 与松手后的规划用同一套规则，松手时其他缩略图不会再跳一下。
        var frames = ThumbnailPlanner.baseFrames(clients: registry.clients, profile: preview, screens: screens)
        frames[id] = nil
        let followers = windowManager.moveVisible(frames)
        session.interactingWindows.formUnion(followers)
        syncResize = SyncResizeState(source: id, followers: followers)
    }

    /// 每次重算时调用：用户拖的那个缩略图已不在拖动（松手、被隐藏或客户端退出）时，
    /// 放开跟着动的窗口，这次重算就会按配置摆放它们。
    func releaseSyncResizeFollowers() {
        guard let sync = syncResize, !session.interactingWindows.contains(sync.source) else { return }
        syncResize = nil
        session.interactingWindows.subtract(sync.followers)
    }

    /// `frame` 与拖动前的基准 frame 相比有没有改尺寸。取不到基准时（客户端刚消失）当作没改，不影响其他角色。
    func isResized(_ id: WindowID, frame: ScreenRect) -> Bool {
        guard let start = dragContext(for: id)?.startFrame else { return false }
        return abs(start.width - frame.width) >= Self.sizeTolerance
            || abs(start.height - frame.height) >= Self.sizeTolerance
    }

    /// 拖动后要保存的记录。尺寸与默认尺寸相差不到半点时视为默认，宽高写 nil，以后改默认尺寸时这个缩略图跟着变。
    func draggedLayout(_ frame: ScreenRect) -> ThumbnailLayout {
        let defaultSize = profile.thumbnail.defaultSize
        let isDefaultSize = abs(frame.width - defaultSize.width) < Self.sizeTolerance
            && abs(frame.height - defaultSize.height) < Self.sizeTolerance
        return ThumbnailLayout(x: frame.x, y: frame.y, width: isDefaultSize ? nil : frame.width,
                               height: isDefaultSize ? nil : frame.height)
    }
}
