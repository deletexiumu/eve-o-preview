# 跨平台测试用例

macOS 与 Windows 两份 Core 用同一批用例对齐行为（[架构文档 5.4 节](../../docs/windows/architecture.md)）。
每个用例只有「输入 + 期望输出」的数据，不含任何语言的代码。

| 目录 | 内容 | macOS 的一致性测试 | Windows 的一致性测试 |
| --- | --- | --- | --- |
| [title](title/README.md) | 窗口标题 → 身份与显示标题 | `SharedFixtureTests.swift` | `eveo-core/tests/shared_fixtures.rs` |
| [cycle](cycle/README.md) | 循环组与登录客户端的下一个目标 | 同上 | 同上 |
| [character-order](character-order/README.md) | 角色列表的手动顺序：显示、移动、拖动时的落点 | `SharedCharacterOrderFixtureTests.swift` | `eveo-core/tests/shared_character_order.rs` |
| [clients](clients/README.md) | 一批候选窗口 → 每个进程的主窗口 | 同上 | 同上 |
| [ime-follow](ime-follow/README.md) | 输入法候选框跟随：单击与拖动的判定、锚点的取用、摆放的范围与位置 | `SharedImeFollowFixtureTests.swift` | `eveo-core/tests/shared_ime_follow.rs` |
| [layout](layout/README.md) | 吸附、边缘判断、尺寸夹取、拉回屏幕、基准位置、放大与裁剪 | `SharedLayoutFixtureTests.swift` | `eveo-core/tests/shared_layout.rs` |
| [config](config/README.md) | 配置文件 → 迁移、校验后的配置与改正的字段 | `SharedConfigFixtureTests.swift` | `eveo-core/tests/shared_config.rs` |
| [hotkey](hotkey/README.md) | 热键字符串的解析、规划（去重与拒绝）、鼠标热键的匹配、一次性默认值 | `SharedHotkeyFixtureTests.swift` | `eveo-core/tests/shared_hotkey.rs` |
| [update-manifest](update-manifest/README.md) | 更新清单的验签、各平台的最新版、中间版本与应拒收的清单 | `UpdateManifestTests.swift` | `eveo-core/src/update/manifest_tests.rs` |
| [planner](planner/README.md) | 缩略图规划：两遍定位、可见性、外观、提醒与定时重算 | `SharedPlannerFixtureTests.swift` | `eveo-core/tests/shared_planner.rs` |
| [combat-stats](combat-stats/README.md) | 战斗统计（DPS 提示）：日志行 → 样本、滑动窗口、数字写法、武器归类、显示模型、图标几何 | `SharedCombatStatsFixtureTests.swift` | `eveo-core/tests/shared_combat_stats.rs` |
| [load](load/README.md) | 客户端负载：由累计值求占用、限制前后对比的阶段与平均值、变化率 | `SharedLoadFixtureTests.swift` | `eveo-core/tests/shared_load.rs` |
| [overview](overview/README.md) | 自带总览：总览文件夹的位置，该不该写、怎么写 | `SharedOverviewFixtureTests.swift` | `eveo-core/tests/shared_overview.rs` |
| [reply](reply/README.md) | 回复翻译：语言代码、频道键、回复语言、提示词与答复、行话匹配、候选术语、译文标色 | `SharedReplyFixtureTests.swift` | `eveo-core/tests/shared_reply.rs` |

规则：

1. 改解析或规则时先改这里的用例与设计文档，再改两端的实现。只改一端时，另一端的一致性测试会失败。
2. 用例里的角色名都是虚构的。
3. 改动 `shared/` 会同时触发 macOS 与 Windows 两个工作流。
4. 期望输出的 JSON 结构写在各目录的 `README.md` 里。
