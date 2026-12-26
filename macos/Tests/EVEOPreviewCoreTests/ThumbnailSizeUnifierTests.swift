// SPDX-License-Identifier: GPL-3.0-or-later
//
// Profile.unifyThumbnailSizes 的用例（「预览与布局」页的统一尺寸），与 Windows 版 bind.rs 的用例对应。

import Testing
import EVEOPreviewCore

/// 统一尺寸：按默认尺寸、按活动客户端、来源没调过大小、来源不存在。
struct ThumbnailSizeUnifierTests {
    /// Aria 调过大小，Kade 没调过（宽高为 nil），Lin 调成另一个大小；三条的位置各不相同。
    private func profile() -> Profile {
        var profile = Profile(id: "p", name: "Main")
        profile.layouts = [
            "Aria": ThumbnailLayout(x: 10, y: 20, width: 500, height: 280),
            "Kade": ThumbnailLayout(x: 600, y: 20),
            "Lin": ThumbnailLayout(x: 1200, y: 20, width: 320, height: 180),
        ]
        return profile
    }

    /// 按默认尺寸：只清宽高，位置不动。
    @Test func toDefaultKeepsPositions() {
        var profile = profile()
        profile.unifyThumbnailSizes(to: .defaultSize)
        #expect(profile.layouts["Aria"] == ThumbnailLayout(x: 10, y: 20))
        #expect(profile.layouts["Lin"] == ThumbnailLayout(x: 1200, y: 20))
    }

    /// 按活动客户端：全部抄它的宽高，位置不动；它自己不变。
    @Test func toCharacterCopiesItsSize() {
        var profile = profile()
        profile.unifyThumbnailSizes(to: .character("Aria"))
        #expect(profile.layouts["Aria"] == ThumbnailLayout(x: 10, y: 20, width: 500, height: 280))
        #expect(profile.layouts["Kade"] == ThumbnailLayout(x: 600, y: 20, width: 500, height: 280))
        #expect(profile.layouts["Lin"] == ThumbnailLayout(x: 1200, y: 20, width: 500, height: 280))
    }

    /// 活动客户端没调过大小：等于全部改回默认尺寸。
    @Test func toUnsizedCharacterMeansDefault() {
        var profile = profile()
        profile.unifyThumbnailSizes(to: .character("Kade"))
        for layout in profile.layouts.values {
            #expect(layout.width == nil && layout.height == nil)
        }
    }

    /// 配置里没有那个角色的记录：什么也不改。
    @Test func toUnknownCharacterIsNoop() {
        var profile = profile()
        let before = profile
        profile.unifyThumbnailSizes(to: .character("Nobody"))
        #expect(profile == before)
    }

    /// 同步缩放的保存：来源写入新位置与尺寸，其他角色只改尺寸；不同步时其他角色不变。
    @Test func setLayoutWithAndWithoutSync() {
        let layout = ThumbnailLayout(x: 50, y: 60, width: 480, height: 270)
        var synced = profile()
        synced.setThumbnailLayout(layout, for: "Aria", syncSizes: true)
        #expect(synced.layouts["Aria"] == layout)
        #expect(synced.layouts["Kade"] == ThumbnailLayout(x: 600, y: 20, width: 480, height: 270))
        #expect(synced.layouts["Lin"] == ThumbnailLayout(x: 1200, y: 20, width: 480, height: 270))
        var single = profile()
        single.setThumbnailLayout(layout, for: "Aria", syncSizes: false)
        #expect(single.layouts["Aria"] == layout && single.layouts["Kade"] == profile().layouts["Kade"])
    }

    /// 新窗口的尺寸：没有在线角色时看全部记录，取最多的（差零点几算同一种）；一样多时取角色名靠前的。
    /// 在线角色优先的规则由 shared/fixtures/planner 的用例核对。
    @Test func newSizePicksMostCommon() {
        #expect(profile().newThumbnailSize(clients: []) == ScreenSize(width: 500, height: 280))
        var majority = profile()
        majority.layouts["Mori"] = ThumbnailLayout(x: 0, y: 0, width: 320.3, height: 179.8)
        #expect(majority.newThumbnailSize(clients: []) == ScreenSize(width: 320, height: 180))
        var unsized = profile()
        unsized.setAllThumbnailSizes(width: nil, height: nil)
        #expect(unsized.newThumbnailSize(clients: []) == nil)
    }

    /// 拖动中的预览与保存后的规划相同：其他角色与登录界面都变成同样大小，位置不变。
    @Test func baseFramesMatchPlanAfterCommit() {
        let clients = [Fixtures.character("Aria", id: 1, pid: 101), Fixtures.character("Kade", id: 2, pid: 102),
                       Fixtures.client(3, pid: 103, .login)]
        var synced = profile()
        synced.setThumbnailLayout(ThumbnailLayout(x: 10, y: 20, width: 480, height: 270), for: "Aria", syncSizes: true)
        let frames = ThumbnailPlanner.baseFrames(clients: clients, profile: synced, screens: [])
        let plan = ThumbnailPlanner.plan(Fixtures.plannerInput(clients: clients, profile: synced))
        #expect(frames[WindowID(rawValue: 2)] == ScreenRect(x: 600, y: 20, width: 480, height: 270))
        #expect(frames[WindowID(rawValue: 3)]?.size == ScreenSize(width: 480, height: 270))
        #expect(frames[WindowID(rawValue: 2)] == plan.presentations[1].frame)
    }
}
