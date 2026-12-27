# 自带总览的用例

规则见 [设计文档第 4 节](../../../docs/design-overview-pack.md)。`cases.json` 有三组：

- `folders`：总览文件夹的位置。`configured` 是配置里的日志目录（可以为 `null`），`documents` 是「文稿」或「文档」文件夹，`expected` 是总览文件夹。`macos` 与 `windows` 各一份，路径的写法不同，每端只跑自己的。
- `plans`：判断。`folder` 是 `EVE` 文件夹的情况（`found`、`missing`、`denied`），`file` 是目标文件的散列（没有文件时为 `null`），`released` 是发布过的版本，最后一项是当前版。`status` 是得到的状态，`write` 是要做的写入：`none`、`create`（只在不存在时创建）、`replace`（替换旧版）。写入成功后状态变成 `current`，`status` 是写入前的。
- `worst`：几份总览各自的状态 → 页面上显示哪一份（`index`）。
