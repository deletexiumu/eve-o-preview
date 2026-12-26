# 输入法候选框跟随用例

规则见 [设计文档](../../../docs/design-ime-follow.md) 第 3 节。坐标是左上角为原点、y 向下的全局坐标。`cases.json` 有三组，`anchors` 两端都跑，`placement` 与 `area` 只有 macOS 跑（Windows 由输入法自己摆放候选框）：

```json
{
  "anchors": [
    { "name": "用例说明", "steps": [
      { "op": "press", "point": { "x": 300, "y": 800 } },
      { "op": "release", "point": { "x": 302, "y": 803 }, "window": 1, "rect": { "x": 100, "y": 50, "width": 1600, "height": 900 }, "scale": 1, "expected": true },
      { "op": "resolve", "window": 1, "rect": { "x": 100, "y": 50, "width": 1600, "height": 900 }, "expected": { "x": 300, "y": 800 } }
    ] }
  ],
  "placement": [
    { "name": "用例说明", "anchor": { "x": 500, "y": 400 }, "size": { "width": 510, "height": 32 }, "area": { "x": 0, "y": 0, "width": 1920, "height": 1040 }, "scale": 1, "expected": { "x": 484, "y": 426 } }
  ],
  "area": [
    { "name": "用例说明", "anchor": { "x": 500, "y": 900 }, "window": {}, "screens": [], "expected": null }
  ]
}
```

- `anchors`：对同一本锚点簿依次执行 `steps`。`op` 有五种：
  - `press`：左键按下。
  - `release`：在客户端 `window` 上松开，`expected` 是有没有记下锚点。
  - `cancel`：松开时指针不在客户端上，没有期望。
  - `retain`：`windows` 是仍在线的客户端，没有期望。
  - `resolve`：取锚点，`expected` 为 `null` 表示没有。
- `placement`：候选框的左上角，按 1e-6 的误差比较（取整在平台层）。
- `area`：候选框允许摆放的范围。`screens` 的每一项是 `frame`、`visibleFrame`、`isMain`、`scale`；`expected` 为 `null` 表示没有显示器。
