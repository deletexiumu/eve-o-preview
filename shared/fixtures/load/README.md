# 负载与限制前后对比

规则见 [docs/design-fps-limit.md](../../../docs/design-fps-limit.md) 第 3 节。`cases.json` 有三组：

| 组 | 对应的函数 |
| --- | --- |
| `comparison` | `LoadComparison`：从时刻 0 开始，每秒推进一次 |
| `meter` | `LoadMeter`：由累计值求占用 |
| `change` | `LoadComparison.change`：变化率 |

`comparison` 的字段：

- `clients`、`active`：开始时在线的客户端 PID 与正在使用的客户端（可为 `null`）。
- `segments`：每秒的输入，按顺序各用到 `until` 那一秒为止（含）。`applied`、`converged` 对应 `Tick` 的同名字段，`samples` 的键是 PID。
- `phases`：`[时刻, 阶段]`，那一秒推进之后处于这个阶段，直到下一项。
- `end`：在 `at` 那一秒结束。`result` 是 `finished` 或中止的原因；`finished` 时另有每个客户端与合计的前后平均值。

样本的 `cpu`、`gpu` 是百分比，`memory` 是字节；`gpu` 为 `null` 表示读不到。帧数只有 macOS 有，不在共用用例里。
比较浮点数时允许 0.000001 的误差。
