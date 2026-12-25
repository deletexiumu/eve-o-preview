# shared

macOS 版与 Windows 版共用的数据与工具。目录规划见 [Windows 版架构方案](../docs/windows/architecture.md) 5.1 节。

| 目录 | 内容 | 状态 |
| --- | --- | --- |
| `static/` | 星图与物品数据 `eve-static.json`、武器名到图标的数据 `eve-weapons.json`（[战斗统计](../docs/design-combat-stats.md)），以及从 CCP 的 SDE 生成它们的 `build-sde-data.py` | 已移入（M1） |
| `l10n/` | 8 种语言的界面文案（TOML），生成 Swift 与 Rust 代码 | M5 |
| `lexicon/` | 行话对照表 `glossary.toml`（回复翻译的候选术语与正向翻译的钉词，[回复翻译设计](../docs/design-reply-translation.md) 5.1 节），由 `tools/gen_glossary.py` 生成两端的源码。情报用语、舰船缩写仍在两端的代码里 | 行话对照表已加入 |
| `providers/` | 翻译服务预设与提示词模板 | 随 Windows 版的翻译功能加入 |
| `schema/` | `config.json`、`state.json` 的 JSON Schema | M2 |
| [`fixtures/`](fixtures/README.md) | 两端共用的测试用例，各自的一致性测试逐个核对 | 标题、循环、主窗口挑选（M2a）与配置（M2b）已加入，其余随 M2 加入 |
| `tools/` | 生成脚本，只用 Python 3 标准库：`gen_l10n.py`（界面文案）、`gen_glossary.py`（行话对照表），`--check` 只校验并核对生成结果 | 随 `l10n/` 加入 |

改这里的文件会同时触发两个平台的检查（维护者 Mac 上的 `scripts/verify_macos.sh` 与 `.github/workflows/windows.yml`）。

重新生成星图数据：在仓库根目录运行 `python3 shared/static/build-sde-data.py`，`--check` 只比较 SDE 版本。macOS 的打包脚本 `macos/scripts/build-app.sh` 把它复制进应用包。
