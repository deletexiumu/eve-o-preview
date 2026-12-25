// SPDX-License-Identifier: GPL-3.0-or-later
//
// 「客户端」页的角色列表（架构文档 7.4 节）：每个角色一行，在线状态、角色名、高亮颜色、显示缩略图开关，
// 各列在不同长度的角色名之间对齐。
//
// 顺序可以手动调整：拖动行首的手柄（强调色横线示意落点，靠近上下边缘时自动滚动），或在右键菜单里移动。
// 顺序的规则在 Core 的 CharacterOrder，与 Windows 版相同。分组表单里的 ForEach 不支持 onMove，所以自己处理拖动；
// 不用系统的拖放（draggable）：它会把角色名当成内容拖进别的应用，也分不出落在一行的上半还是下半。

import AppKit
import SwiftUI
import EVEOPreviewCore

/// 角色列表的一组。
struct CharacterListSection: View {
    /// 视图模型。
    let model: SettingsViewModel

    /// 一次拖动的状态。
    private struct DragState {
        /// 被拖的角色。
        let name: String
        /// 拖动开始时的列表。拖动期间一直显示它：有角色上线或下线时列表不在手里变化，松手后再更新。
        let names: [String]
        /// 指针在窗口里的纵坐标。
        var pointerY: Double
    }

    /// 正在进行的拖动；nil 表示没有在拖动。
    @State private var drag: DragState?
    /// 当前显示着的各行在窗口里的位置，用来把指针换算成落点。
    @State private var rowFrames: [String: CGRect] = [:]
    /// 手势是否还在进行。手势被系统打断时不会调用 onEnded，但这个值会复位，据此清掉拖动状态。
    @GestureState private var isGestureActive = false

    var body: some View {
        Section {
            let names = drag?.names ?? model.characterNames
            if names.isEmpty {
                Text(L10n.settings.noCharacters).foregroundStyle(.secondary)
            } else {
                rows(names)
            }
        } header: {
            HStack {
                Text(L10n.settings.charactersHeader)
                Spacer()
                // 只在调整过顺序时出现。
                if !model.profile.characterOrder.isEmpty {
                    Button(L10n.settings.sortByName) { model.resetCharacterOrder() }
                        .controlSize(.small)
                }
            }
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                Text(L10n.settings.characterOrderHint)
                Text(L10n.settings.charactersFooter)
            }
            .foregroundStyle(.secondary)
        }
        // 正常松手时 onEnded 已经清掉；这里只兜住手势被打断的情况。
        .onChange(of: isGestureActive) { _, active in
            if !active { drag = nil }
        }
    }

    /// 各行，连同落点线与右键菜单。
    private func rows(_ names: [String]) -> some View {
        let geometry = listGeometry(names)
        let slot = drag.flatMap { insertionSlot($0) }
        return ForEach(Array(names.enumerated()), id: \.element) { index, name in
            let isDragged = drag?.name == name
            CharacterRow(model: model, name: name, isOnline: model.onlineCharacters.contains(name),
                         isMovable: names.count > 1, handleGesture: dragGesture(name))
                // 被拖的行留在原处并变淡，落点由横线示意。
                .opacity(isDragged ? 0.5 : 1)
                .background { if isDragged { EdgeAutoscroller() } }
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { rowFrames[name] = $0 }
                // 滚出去而被回收的行不再更新位置，留着会算错落点。
                .onDisappear { rowFrames[name] = nil }
                // 第 index 条缝在这一行上方；最后一条缝在最后一行下方。
                .overlay(alignment: .top) {
                    if slot == index { insertionLine(name, geometry, above: true, isOutermost: index == 0) }
                }
                .overlay(alignment: .bottom) {
                    if slot == names.count, index == names.count - 1 {
                        insertionLine(name, geometry, above: false, isOutermost: true)
                    }
                }
                .contentShape(Rectangle())
                .contextMenu { moveMenu(name, index: index, count: names.count) }
        }
    }

    /// 右键菜单：不用拖动也能调整顺序，跨过很多行时也更省事。
    @ViewBuilder private func moveMenu(_ name: String, index: Int, count: Int) -> some View {
        Button(L10n.hotkeys.moveUp) { model.stepCharacter(name, by: -1) }
            .disabled(index == 0)
        Button(L10n.hotkeys.moveDown) { model.stepCharacter(name, by: 1) }
            .disabled(index == count - 1)
        Divider()
        // 偏移不小于列表长度就是移到两端。
        Button(L10n.settings.moveToTop) { model.stepCharacter(name, by: -count) }
            .disabled(index == 0)
        Button(L10n.settings.moveToBottom) { model.stepCharacter(name, by: count) }
            .disabled(index == count - 1)
    }

    /// 落点线，画在两行之间的缝里。行的内容四周有表单加的留白，线要移到留白之外。
    ///
    /// `isOutermost` 表示最上或最下的缝，它贴着分组的边框，边框以外的部分会被裁掉，
    /// 所以线不再骑在缝上，而是收进框内 1 点。
    private func insertionLine(_ name: String, _ geometry: (top: Double, pitch: Double)?,
                               above: Bool, isOutermost: Bool) -> some View {
        let margin = max(0, ((geometry?.pitch ?? 0) - (rowFrames[name]?.height ?? 0)) / 2)
        // 线高 2 点：外移 margin + 1 时中线正好在缝上，外移 margin - 1 时整条线在框内。
        let outward = isOutermost ? margin - 1 : margin + 1
        return Capsule()
            .fill(Color.accentColor)
            .frame(height: 2)
            .offset(y: above ? -outward : outward)
            .allowsHitTesting(false)
    }

    // MARK: - 拖动

    /// 手柄上的拖动手势。坐标用窗口坐标：页面滚动时行的位置会变，指针的不变。
    private func dragGesture(_ name: String) -> some Gesture {
        DragGesture(minimumDistance: 3, coordinateSpace: .global)
            .updating($isGestureActive) { _, active, _ in active = true }
            .onChanged { value in
                if drag?.name == name {
                    drag?.pointerY = value.location.y
                } else {
                    drag = DragState(name: name, names: model.characterNames, pointerY: value.location.y)
                }
            }
            .onEnded { value in
                guard var ended = drag, ended.name == name else { return }
                ended.pointerY = value.location.y
                drag = nil
                // 按松手那一刻显示的列表解释落点；放回原处时没有去处，不改配置。
                if let slot = insertionSlot(ended),
                   let destination = CharacterOrder.destination(slot: slot, dragging: name, shown: ended.names) {
                    model.moveCharacter(name, to: destination)
                }
            }
    }

    /// 指针落在哪条缝；行的位置还没量出来时为 nil。
    private func insertionSlot(_ drag: DragState) -> Int? {
        guard let geometry = listGeometry(drag.names) else { return nil }
        return CharacterOrder.insertionSlot(pointerY: drag.pointerY - geometry.top, rowPitch: geometry.pitch,
                                            count: drag.names.count)
    }

    /// 列表顶端在窗口里的纵坐标与行距。各行同高，由任意两个相邻且显示着的行推出，
    /// 所以列表的一部分滚到窗口外时也能算。
    private func listGeometry(_ names: [String]) -> (top: Double, pitch: Double)? {
        for index in names.indices.dropLast() {
            guard let first = rowFrames[names[index]], let second = rowFrames[names[index + 1]] else { continue }
            // 先转成 Double：元组里的 CGFloat 不会自动转换，混着写编不过。
            let middle = Double(first.midY), pitch = Double(second.midY) - middle
            if pitch > 0 { return (middle - pitch * (Double(index) + 0.5), pitch) }
        }
        return nil
    }
}

/// 拖动期间让所在的滚动视图在指针靠近上下边缘时自动滚动。
///
/// 只在拖动时放进被拖的那一行，随它出现而开始，随它移除而停止，不需要另外的开关。
private struct EdgeAutoscroller: NSViewRepresentable {
    func makeNSView(context: Context) -> ScrollerView { ScrollerView() }
    func updateNSView(_ view: ScrollerView, context: Context) {}

    /// 不画任何东西的视图，借它找到外层的滚动视图。
    final class ScrollerView: NSView {
        /// 离边缘多近时开始滚动，单位是点。
        private static let edge: CGFloat = 40
        /// 每次滚动的距离，单位是点；与 Windows 版相同。
        private static let step: CGFloat = 8
        /// 每帧检查一次的任务。
        private var task: Task<Void, Never>?

        /// 进入窗口时开始，离开时停止。
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            task?.cancel()
            guard window != nil else { return }
            task = Task { [weak self] in
                // 指针停着不动时也要继续滚，所以按时间检查，不依赖鼠标事件。
                while !Task.isCancelled {
                    // 视图没先离开窗口就被释放时，没人来取消任务，在这里自己退出。
                    guard let self else { return }
                    self.scrollIfNearEdge()
                    try? await Task.sleep(for: .milliseconds(16))
                }
            }
        }

        /// 指针靠近可见区域的上下边缘时滚动一步，不滚出内容的两端。
        private func scrollIfNearEdge() {
            guard let window, let scrollView = enclosingScrollView else { return }
            let clip = scrollView.contentView
            let pointer = clip.convert(window.mouseLocationOutsideOfEventStream, from: nil)
            // 标题栏盖住的部分不算可见区域。
            let insets = scrollView.contentInsets
            let top = clip.bounds.minY + insets.top, bottom = clip.bounds.maxY - insets.bottom
            // SwiftUI 的滚动内容自上而下（翻转坐标），y 越大越靠下。
            var bounds = clip.bounds
            if pointer.y < top + Self.edge {
                bounds.origin.y -= Self.step
            } else if pointer.y > bottom - Self.edge {
                bounds.origin.y += Self.step
            } else {
                return
            }
            let target = clip.constrainBoundsRect(bounds).origin
            guard target != clip.bounds.origin else { return }
            clip.scroll(to: target)
            scrollView.reflectScrolledClipView(clip)
        }
    }
}

/// 一个角色的行。
///
/// 列从左到右：拖动手柄、在线状态、角色名、高亮颜色、「显示缩略图」文字与开关。角色名占满剩余宽度，
/// 其余各列宽度固定并靠右，所以不论角色名多长，各行的颜色块、「默认」与开关都上下对齐。
private struct CharacterRow<DragHandle: Gesture>: View {
    /// 颜色列的宽度：放得下颜色块加「默认」或「重置」按钮（各语言里最长的是俄语的「По умолчанию」与法语的「Réinitialiser」，约 130 点；
    /// 西班牙文的「默认」用较短的「Por defecto」）。留出余量取 150 点。
    static var colorColumnWidth: CGFloat { 150 }

    /// 视图模型。
    let model: SettingsViewModel
    /// 角色名（区分大小写，与配置里的键一致）。
    let name: String
    /// 角色当前是否有客户端在线。
    let isOnline: Bool
    /// 能否拖动；只有一个角色时没有顺序可调。
    let isMovable: Bool
    /// 手柄上的拖动手势，由列表提供（落点要按整个列表算）。
    let handleGesture: DragHandle

    var body: some View {
        HStack(spacing: 12) {
            // 拖动手柄。命中区域比图标大一圈，容易按中。
            Image(systemName: "line.3.horizontal")
                .foregroundStyle(isMovable ? .secondary : .quaternary)
                .frame(width: 18, height: 24)
                .contentShape(Rectangle())
                .gesture(handleGesture, isEnabled: isMovable)
                .help(L10n.settings.reorderHandleHelp)
                .accessibilityLabel(L10n.settings.reorderHandleHelp)
            // 在线状态：绿点在线，灰点离线。
            Circle()
                .fill(isOnline ? Color.green : Color.secondary.opacity(0.4))
                .frame(width: 8, height: 8)
                .help(isOnline ? L10n.settings.online : L10n.settings.offline)
            // 角色名占满剩余宽度，把后面的各列推到右侧；过长时截掉中间，悬停显示全名。
            Text(name)
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: .infinity, alignment: .leading)
                .help(name)
            // 按角色的高亮颜色；为空时用「预览与布局」页的全局颜色。固定列宽，颜色块在各行同一位置。
            OptionalHexColorPicker(hex: model.highlightColor(name), fallback: model.profile.overlay.highlightColor)
                .frame(width: Self.colorColumnWidth, alignment: .leading)
                .help(L10n.settings.highlightColorHelp)
            // 文字与开关分开放：带标签的开关在分组表单里会把文字与开关拉开到两端，各行的文字位置就不一致了。
            Text(L10n.settings.showThumbnail)
                .lineLimit(1)
                .fixedSize()
                // 开关自己带同样的标签，这段文字只给眼睛看，避免旁白读两遍。
                .accessibilityHidden(true)
            // 关掉即加入隐藏名单（持久化），与会话内的「全部隐藏」不同。
            Toggle(L10n.settings.showThumbnail, isOn: model.showsThumbnail(name))
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
        }
    }
}
