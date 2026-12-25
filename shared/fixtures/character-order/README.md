# 角色列表顺序用例

设置窗口的角色列表可以手动排序，顺序存在配置方案的 `characterOrder`。`cases.json` 有五组：

```json
{
  "arranged": [
    { "name": "用例说明", "known": ["A", "B", "C"], "order": ["C"], "expected": ["C", "A", "B"] }
  ],
  "moving": [
    { "name": "用例说明", "character": "C", "before": "A", "known": ["A", "B", "C"], "order": [], "expected": ["C", "A", "B"] }
  ],
  "stepping": [
    { "name": "用例说明", "character": "A", "offset": 1, "known": ["A", "B"], "order": [], "expected": ["B", "A"] }
  ],
  "insertionSlot": [
    { "name": "用例说明", "pointerY": 70, "rowPitch": 60, "count": 3, "expected": 1 }
  ],
  "destination": [
    { "name": "用例说明", "slot": 0, "character": "B", "shown": ["A", "B"], "expected": { "before": "A" } }
  ]
}
```

- `known`：已知角色，已按名称排好且不重复（两端各自的名称排序规则不同，不在这里比较）。
- `order`：配置里的 `characterOrder`。`moving` 与 `stepping` 的期望是新的 `characterOrder`，`arranged` 的期望是显示的顺序。
- `moving` 的 `before` 为 `null` 表示放到最后。
- `insertionSlot`：第几条缝，0 在第一行上方，`count` 在最后一行下方。
- `destination` 的期望为 `null` 表示没有移动；否则 `before` 是目标角色，`before` 为 `null` 表示放到最后。
