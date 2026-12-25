# 输入法候选框跟随的设计

在 EVE 里用输入法打字时，候选框不出现在输入的地方：macOS 上固定在主屏左下角，Windows 上不显示或落在窗口右下角。本功能把候选框移到用户最后一次在客户端里单击的位置旁边。macOS 与 Windows 两端的行为相同，本文是两端共用的规格。

相关文档：[macOS 版架构](macos/architecture.md)、[Windows 版架构方案](windows/architecture.md)。

## 1 原因与实测

| 编号 | 事实 | 依据 |
| --- | --- | --- |
| I1 | macOS：EVE 的 `CcpContentView` 对 `firstRectForCharacterRange` 固定返回零矩形，输入法把候选框放在主屏左下角 | 反汇编 `_trinity_metal.so`；用返回值相同的测试窗口实测（2026-12-25，微信输入法 3.0.5） |
| I2 | macOS：候选框是输入法进程自己的窗口。有辅助功能权限的进程可以设它的 `AXPosition`；每次组字开始时移一次，这次组字期间不会被放回。候选框先在左下角停留约 7 毫秒 | 同上；另在真实客户端里实测过（窗口模式、副屏） |
| I2b | macOS：上次组字的窗口还没销毁就开始下一次组字时，微信输入法重用同一个窗口：不再发 `AXWindowCreated`，只把窗口移回左下角，并发 `AXWindowMoved` | 用测试窗口连续组字 4 次实测（2026-12-25，微信输入法 3.0.5） |
| I2a | EVE 自己在光标处画正在输入的拼音，候选框要让出这一行 | 真实客户端的截图 |
| I3 | Windows：EVE 吞掉 `WM_IME_SETCONTEXT`，TSF 桥接层以为游戏自己画候选框，所以不显示。向 EVE 的默认 IME 窗口补发 `WM_IME_SETCONTEXT(1, 0x0F)`（`ISC_SHOWUIALLCANDIDATEWINDOW`，全部候选窗口）后会显示 | 2026-11-28 的脚本与日志，已日常使用一个月 |
| I4 | Windows：EVE 不建系统光标，也不调 `ImmSetCompositionWindow`、`ImmSetCandidateWindow` | 同上 |
| I5 | Windows：普通权限（完整性级别 0x2000、无 UIAccess）的进程可以移动微信输入法与微软拼音的候选窗 | 实测（2026-12-25） |
| I6 | Windows：微信输入法每次按键把候选窗放回原处 1～2 次，所以每次事件都要重新移动 | 同上 |

两端都读不到 EVE 真正的输入光标。读游戏内存或注入代码可以做到，但违反本项目的原则，不做。

## 2 范围与决定

| 编号 | 决定 |
| --- | --- |
| D1 | 目标位置取用户在该客户端里最后一次**左键单击**的地方。拖动（转视角、框选、拖窗口）不算单击 |
| D2 | 不注入、不读写游戏内存、不向游戏发送键盘或鼠标输入。对 EVE 只有一种动作：Windows 上向系统的默认 IME 窗口发 `WM_IME_SETCONTEXT`，macOS 上没有 |
| D3 | 只在 EVE 客户端位于前台时移动候选框；在其他应用里打字完全不受影响 |
| D4 | 配置 `general.imeFollow`（布尔，默认 `true`），两端都放在「通用」页。关掉后立即停止全部监听 |
| D5 | macOS 用现有的辅助功能权限，没有权限时不工作，不另外弹提示 |
| D6 | Windows 只对中、日、韩键盘布局的客户端线程发消息（3.4 节），其他语言的用户不受影响 |
| D7 | 用键盘打开聊天框时位置不更新，属于已知限制，写进说明 |

## 3 两端共用的规则（Core，纯逻辑）

坐标一律是左上角为原点、y 向下的全局坐标；Windows 是物理像素，macOS 是点。共用用例在 `shared/fixtures/ime-follow/`。

### 3.1 单击的判定

`ImeAnchorBook.press(point)` 记下左键按下的位置。`release(point, window, rect, scale)` 在松开时调用，`window` 是松开点下最上层的窗口、且必须是客户端，`rect` 是它此刻的矩形（Windows 用客户区；macOS 用窗口矩形，含标题栏）。窗口按松开点归属，不看前台：点后台客户端时，前台可能还没换过来。

- 没有配对的按下、按下点或松开点不在 `rect` 内：不记，返回 false。矩形的左、上边算在内，右、下边不算。
- 横向或纵向移动**超过** `6 × scale`（等于时仍算单击）：是拖动，不记，返回 false。
- 其余情况把**按下点**记为该窗口的锚点，返回 true。锚点存成相对 `rect` 左上角的偏移，另存当时的尺寸，窗口移动后仍然有效。

不论结果如何，配对的按下都被清掉。松开点不在客户端上时调 `cancel()` 清掉。左右键交换时以主键为准。

### 3.2 锚点的取用

`resolve(window, rect)`，两条都要求记下时的宽、高与现在各相差不超过 1（窗口缩放后旧偏移已经不对）：

1. 该窗口自己的锚点。
2. 否则取**最近一次**在任何客户端里记下的锚点。多开时各客户端的界面布局通常相同，用热键切过来直接打字时也有合理的位置。
3. 都没有：返回空，不移动候选框。

`retain(windows)` 只留下仍在线的客户端的锚点；第 2 条用的「最近一次」单独保存，不随之删除。

### 3.3 摆放

`ImePlacement.origin(anchor, size, area, scale)`，返回候选框左上角。`area` 是锚点所在显示器（不在任何显示器内时取最近的）的工作区；客户端盖满整个显示器时用显示器全部范围。Core 返回小数，平台层四舍五入到整数。

```text
margin = 8 × scale
x = anchor.x − 16 × scale，夹到 [area.left + margin, area.right − width − margin]
y = anchor.y + 26 × scale                       // 放在输入行下方
若 y + height > area.bottom − margin：
    y = anchor.y − height − 38 × scale          // 翻到上方，给 EVE 画的组字文字留出地方
y 夹到 [area.top + margin, area.bottom − height − margin]
```

夹取时上界小于下界就取下界。`scale` 在 Windows 上是显示器 DPI ÷ 96，在 macOS 上恒为 1。

### 3.4 键盘布局（Windows）

`uses_ime(langid)`：主语言是中文（0x04）、日文（0x11）、韩文（0x12）时为真。

## 4 Windows

新模块 `eveo-platform-win/src/ime_follow.rs`，专用线程 `eveo-ime-follow`，自带消息循环。放在主线程不行：I6 要求毫秒级响应，主线程会被设置窗口的绘制与窗口枚举占住。丢弃 `ImeFollow` 时发 `WM_QUIT` 并等线程结束。

- **重入**：等待跨进程调用时，系统可能在本线程上重入 WinEvent 回调。回调只把事件放进队列，并给自己投递一条消息叫醒消息循环，由顶层处理；处理期间不持有队列的借用。
- **前台**：`EVENT_SYSTEM_FOREGROUND` 钩子加每 2 秒核对。钩子**不跳过本进程**，切到自己的回复编辑窗口时才能立即停手。每次移动与补发之前都现读一次 `GetForegroundWindow`。类名与进程名符合 `ClientFilter` 才算客户端，结果按句柄与 PID 缓存。
- **单击**：客户端在前台、且电脑上装有中日韩键盘布局时，每 10 毫秒读一次主键状态（`GetAsyncKeyState` 报告物理键，按 `SM_SWAPBUTTON` 选），否则停掉定时器。看装了哪些布局而不是此刻用哪个，因为先单击聊天框、再切到中文是常见的顺序。不用 `WH_MOUSE_LL`，它会让全系统的鼠标事件都等本线程。不用「上次读取后按过」位，它会被别的调用方读走；短于一次间隔的单击可能漏掉。按着期间指针移开过、或由显示变为隐藏（转视角；`ShowCursor` 与 `SetCursor(NULL)` 两种都算），就调 `cancel()`：游戏可以在松开时把指针放回原处，只比较按下与松开两点会误判成单击。
- **让候选框显示**（I3）：切到前台时立即发一次，再在 60、180、450 毫秒后各补一次；单击后立即与 60 毫秒后；前台期间每 2 秒一次。候选框已显示时跳过；3.4 节不成立时不发。用 `SendMessageTimeoutW(SMTO_ABORTIFHUNG, 100ms)`。
- **候选窗**：按类名前缀识别。`WeType.NativeCandidate.Decoration.` 开头的是阴影窗，其余 `WeType.NativeCandidate.` 开头的是候选窗；同类不止一个时取正显示着的。客户端在前台时每 2 秒核对一次，已挂上的进程里有新的候选窗显示时立即重认；进程变了就对新 PID 重装 `EVENT_OBJECT_SHOW`～`EVENT_OBJECT_LOCATIONCHANGE` 的进程外钩子。移动前核对句柄的 PID 与类名，防止句柄被复用。
- **移动**：候选窗或阴影窗的显示、位置事件（只要 `OBJID_WINDOW`）到来，或刚记下新的单击时，前台是客户端且 `resolve` 有结果时，用 `SetWindowPos` 加 `SWP_ASYNCWINDOWPOS` 移动两个窗口（不改大小、层级与激活状态）；异步是为了输入法卡住时不拖住本线程。阴影窗按两窗尺寸差的一半居中，不用实时位置差，否则会越漂越远。已在目标位置（误差 1 像素内）时不动，所以自己引起的事件不会循环。
- **防争抢**：1 秒内移动超过 240 次说明有别的程序也在移动它，停 5 秒再继续，记一条日志。
- **日志**：线程只把事件放进通道，主线程的定时器取走后写日志：开始与停止、挂上候选窗进程、每个客户端第一次补发与第一次移动、争抢。不记输入的文字（本功能也读不到）。

客户端以管理员运行而本工具不是时，系统会拦下消息。「环境检查」页已有对应提示，不另加。

微软拼音的候选窗属于系统进程，类名是通用的 `ApplicationFrameWindow`，识别特征待真机确认后再加入（可移动已由 I5 确认）。

## 5 macOS

- 平台层新增 `ImeCandidateFollower`，由 `AppCoordinator` 按配置、辅助功能权限与客户端登记表驱动。
- **输入法进程**：正在运行、bundle id 含 `.inputmethod.` 的应用（输入法必须这样命名）。不跟踪「当前输入源」：后台应用读到的不可靠。每个轮询周期核对一次，PID 变了就重建监听。
- **线程**：`AXObserver` 挂在专用线程的运行循环上（写法同 `MouseEventTap`），主线程忙时不拖慢移动。锚点、客户端 PID 与前台状态放在锁里。
- **单击**：主线程上用 `NSEvent.addGlobalMonitorForEvents` 只监听左键。它是旁路监听，不拖慢鼠标事件，也收不到发给本应用自己窗口的事件。同时监听左键拖动，累加事件的位移量，任一方向超过 6 点时调 `cancel()`。原因是 EVE 的 `_trinity_metal.so` 导入了 `CGAssociateMouseAndMouseCursorPosition`，按着左键转视角时光标可能被定住。这时按下与松开的坐标相同，只看坐标会当成单击。松开点下的窗口用 `NSWindow.windowNumber(at:belowWindowWithWindowNumber:)` 取，再用 `CGWindowListCopyWindowInfo` 现读它的 PID 与矩形，不用登记表里最多旧 1 秒的矩形。
- **移动**：收到 `kAXWindowCreatedNotification` 或 `kAXWindowMovedNotification`（I2b）时，前台是客户端且 `resolve` 有结果，用一次 `AXUIElementCopyMultipleAttributeValues` 读位置与尺寸，算好后设 `AXPosition`。**只移动落在主屏左下角的窗口**（左边距不超过 40 点、下边距不超过 60 点，即 I1 的回退位置）：我们自己的回复编辑窗口是非激活面板，在里面打字时前台仍是客户端，但输入法拿得到正确位置，不会落在左下角。「创建」到达时窗口没有落在左下角的，再等 4 毫秒、6 毫秒各重读一次，因为位置可能还没设好。已在目标位置（误差 1 点内）时不动，所以自己引起的「移动」通知不会循环；1 秒内移动超过 60 次时停 5 秒，记一条日志。对回调给出的窗口元素设 0.1 秒消息超时。
- 坐标用 AX 的全局坐标（左上原点）。`area` 由 `NSScreen` 换算，客户端盖满显示器时用整个屏幕。
- 在本应用的回复编辑窗口里打字时，协调器不把前台报成客户端，编辑窗口摆在左下角时候选框也不会被移走。
- 没有客户端在线、停用、失去权限或退出时移除监听、结束线程。
- 探针 `EVEOProbe imefollow <pid> <windowID> [秒数]` 对指定窗口运行同一份代码，可以与正式版同时使用。

## 6 测试

- 共用用例：单击与拖动的判定、锚点的取用、摆放的各种夹取与翻转。
- `shared/fixtures/config` 的基准用例加 `general.imeFollow`。
- 真机：两端各用微信输入法在真实客户端的聊天框里验证：首次单击后打字、换一个聊天框、屏幕底部翻到上方、移动窗口、热键切换客户端后直接打字、转视角后再打字、切到其他应用打字不受影响、开关即时生效。
