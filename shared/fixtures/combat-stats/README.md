# 战斗统计用例

缩略图上的 DPS 提示（[设计](../../../docs/design-combat-stats.md)）。名字都是虚构的，日志行的格式照真实日志。

`cases.json` 的各组：

| 组 | 输入 | 期望 |
| --- | --- | --- |
| `samples` | `line`：一行日志 | `expect`：样本 `{direction, kind, layer?, amount, weapon?}`，不产生样本时为 `null` |
| `tracker` | `window`：统计时长；`steps`：依次在 `at` 时刻记下 `record`（步骤可用自己的 `window`） | 每步的快照 `{incoming, outgoing, repairsIn, repairsOut, idle}` |
| `format` | `value` | `text`：数字的紧凑写法 |
| `classify` | `weapon`、`table`（类别名 → 物品名） | `expect`：图标名 |
| `present` | `snapshot`、`settings`（缺的键取默认值）；武器按关键词归类 | `expect`：显示模型 `{fontSize, lines}`，没有行时为 `null` |
| `reserved` | `text`：画出来的数字 | `expect`：量宽度时代替它的写法 |
| `fit` | `full`、`short`：最宽一行的宽度；`available`、`fontSize` | `shortLabels`、`expect`：是否用短标签与文字大小 |

`glyphs.json` 是图标的几何基准：12×12 的格子，原点在左上角、y 轴向下。`line` 是折线，`poly` 是填充多边形，
`ring` 与 `dot` 是 `[圆心 x, 圆心 y, 半径]`。两端代码里各有一份同样的表，测试逐个比对。
