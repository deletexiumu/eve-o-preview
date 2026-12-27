# 自带总览的设计

应用自带一份 EVE 总览「DeathKnowing 专用总览」，自动放进 EVE 的总览文件夹并保持最新，用户在游戏里导入后使用。两端行为相同，本文是共用的规格。总览本身在独立仓库 `deletexiumu/eve-overview` 里维护，这里只放它的成品。

相关文档：[macOS 版架构](macos/architecture.md)、[Windows 版架构方案](windows/architecture.md)。

## 1 事实

| 编号 | 事实 | 依据 |
| --- | --- | --- |
| O1 | 总览只能在游戏里导入（总览设置 → `Misc` → `Import Settings`）。游戏没有给外部程序的入口 | EVE 帮助中心与各总览包的安装说明 |
| O2 | 导入列表读「文稿/EVE/Overview」（Windows 是「文档\EVE\Overview」）里的 `.yaml`，列表里显示文件名 | 同上；2026-12-27 在维护者的 Mac 上看到 `logs` 就在同一个 `EVE` 文件夹里 |
| O3 | 从没在游戏里导出过总览时，`Overview` 文件夹不存在 | 同一台 Mac |
| O4 | 用户在游戏里导出总览时可以取任何名字，所以同名文件可能是用户自己的 | 游戏的导出窗口 |
| O5 | macOS 上第一次读写「文稿」会弹系统权限提示；没有办法先查询是否已经允许 | TCC 的行为，日志功能已遇到 |

## 2 决定

| 编号 | 决定 |
| --- | --- |
| D1 | 配置 `general.installOverview`（布尔，默认 `true`）：自动放进总览文件夹并保持最新 |
| D2 | 只写自己的那一个文件。同名文件的内容不是我们发布过的任何一版时，视为用户的，不碰 |
| D3 | 只在 `EVE` 文件夹已经存在时才建 `Overview`，不给没装 EVE 的机器建文件夹 |
| D4 | 不删除用户能看到的文件，关掉开关只是不再写。唯一的例外是自己写到一半的临时文件 |
| D5 | 同名文件是用户自己的时，只说明情况并提供「在访达中显示」。用户改名或删掉它以后，下一次检查自动放入自带的版本。不做「覆盖」按钮，也就不用留备份 |
| D6 | macOS 启动时只在已经得到过「文稿」权限的情况下自动放：日志目录用的是自动位置，而且战斗提醒、战斗统计、预警或翻译开着（它们启动时本来就要读「文稿/EVE」），或以前成功读写过总览文件夹（`state.json` 的 `overviewFolderUsed`）。其他情况等用户打开「总览」页时再放，系统的权限提示这时才出现。放好文件后仍要按页上的步骤在游戏里导入，所以没打开过这一页的人不会因此少什么 |
| D7 | Windows 没有权限提示，每次启动都自动放 |
| D8 | 单独一页「总览」，说明有哪些标签、怎么导入。总览里的标签与预设是中文名，其他语言的界面里写明这一点 |

## 3 数据

`shared/static/overview/`：

- `deathknowing.yaml`：成品，字节与 `eve-overview` 仓库的 `dist/DeathKnowing 专用总览.yaml` 相同。`.gitattributes` 标 `-text`，Windows 上检出时不改换行，否则散列对不上。
- `manifest.json`：`name`（写进总览文件夹时的文件名，不含扩展名）、`version`（日期）、`tabs`（标签名，按顺序）、`released`（发布过的每一版的 SHA-256，最后一项是当前这一版）。
- `shared/tools/update_overview.py <成品路径>` 换成新版并在 `released` 末尾加一项；`--check` 核对散列、标签名与文件名，在两端的 CI 里跑。

macOS 由 `build-app.sh` 复制进应用包的 `Resources/overview/`（保留子目录，与仓库里的相对位置一致），用 `BundleStaticDataProvider.bundledFile` 找；Windows 用 `include_bytes!` 嵌进 exe。

## 4 共用的规则（纯逻辑）

### 4.1 总览文件夹

`overviewDirectory(configured, automaticLogs)`：先按现有规则求出日志目录（填成 `Chatlogs`、`Gamelogs` 时取上一级）。它的最后两段是 `EVE/logs`（不分大小写）时，`EVE` 文件夹是它的上一级；否则用自动查找的日志目录的上一级。只看 `logs` 不够：日志的备份放在 `D:\备份\logs` 时，游戏不会去 `D:\备份\Overview` 找总览。总览文件夹是 `EVE` 文件夹下的 `Overview`。

### 4.2 判断

输入：`EVE` 文件夹在不在、目标文件的 SHA-256（没有文件时为空）、开关、`released`。

表里「写」之后的状态是写成功以后的；用例里的 `status` 是写入前的。

| 情况 | 开关开 | 开关关 |
| --- | --- | --- |
| `EVE` 文件夹不在 | `noEVEFolder`，不写 | 同左 |
| `EVE` 文件夹没有权限读（macOS） | `noAccess`，不写 | 同左 |
| 没有文件 | 写，`current` | `missing` |
| 是当前这一版 | `current` | `current` |
| 是以前发布过的一版 | 写，`current` | `outdated` |
| 都不是 | `modified`，不写 | 同左 |

读写出错（云盘上的文件取不回来、文件正被占用、磁盘满）时是 `failed`，等下一个时机再试，不循环重试。日志记错误的种类，不记完整路径。用例在 `shared/fixtures/overview/cases.json`，两端跑同一份。

macOS 上「文稿」的权限被拒后，`fileExists` 对 `EVE` 文件夹返回假，与文件夹不存在分不开。所以用 `opendir` 判断：`EPERM`、`EACCES` 是 `noAccess`，`ENOENT` 是 `noEVEFolder`。

### 4.3 写入

先在总览文件夹里写临时文件并刷到磁盘；名字以 `.` 开头、以 `.tmp` 结尾，不会出现在游戏的导入列表里。`Overview` 不存在时只建这一级。

- 目标原来不存在：用不覆盖的方式落盘（macOS 是 `renamex_np` 加 `RENAME_EXCL`，Windows 是建硬链接再删临时文件；文件系统不支持时改用「只在不存在时创建」直接写）。这期间用户刚好导出了同名文件时，放弃这一次。
- 目标是以前发布过的一版：改名替换。替换前再读一次散列，变了就放弃这一次。

## 5 时机

启动时（macOS 受 D6 约束）、打开「总览」页时、开关或日志目录变化时。都在后台线程做，不占主线程；上一次没做完时不重复开始，做完后用最新的输入再做一次。演示模式不碰磁盘。

## 6 页面

从上到下：

1. 名称、版本与状态行；开关；文件夹路径与「在访达中显示」（Windows 是「打开文件夹」）。`noAccess` 时另有「打开系统设置」。
2. 五个标签各一行：标签名与什么时候用。
3. 游戏里的导入步骤：备份、重置、导入、重新登录；每个账号各导入一次；应用更新带来新版后要重新导入。
