# 回复翻译用例

`cases.json` 分八组，对应[回复翻译设计](../../../docs/design-reply-translation.md) 10 节的表。每组是一个数组，
每个用例有 `name`（说明）与下表的字段。`null` 表示没有值（Swift 的 nil、Rust 的 None）。

| 组 | 输入 | 期望 `expect` |
| --- | --- | --- |
| `normalize` | `input`：语言代码或 `null` | `ReplyTargetRules.normalize` 的结果，无效时为 `null`（3.1 节） |
| `channelKey` | `channels`：翻译频道的数组，每项 `{"name", "id"?}`，同配置文件里的写法 | 频道键（2 节） |
| `resolve` | `source`：源语言代码；`replyTo`、`override`：代码或 `null`；`recent`：最近消息的原文语言代码，旧的在前 | 回复语言代码（3.2 节） |
| `prompt` | `source`、`target`：语言代码；`backCheck`；`text`：用户写的原文；`terms`：`{"source", "target"}` 的数组 | `{"system", "user"}`：系统提示与用户消息的逐字全文（4.1、4.2 节）。`ids` 应为空 |
| `parse` | `answer`：模型答复的文字 | `{"text", "back"}`（`back` 可为 `null`），或字符串 `"malformedAnswer"`（4.3 节） |
| `glossary` | `text` | 行话匹配的结果，按出现的先后：`{"id": 词条 id, "text": 原文里匹配到的文字}`（5.2 节） |
| `candidates` | `text`；`target`：回复语言代码；`staticData`：缺省为 `true`，为 `false` 时不用星图数据 | 候选术语，按顺序：`{"source", "target", "style"}`（5.4 节） |
| `highlight` | `text`：译文；`terms`：`{"target", "style"}` 的数组 | 分段，按顺序：`{"text", "style"}`（5.6 节） |
| `restore` | `text`：模型给的核对行；`terms`：`{"source", "target"}` 的数组 | 术语换回原文写法后的核对行（字符串，5.7 节） |

- `glossary` 与 `candidates` 用生成的行话对照表（`shared/lexicon/glossary.toml`）；`candidates` 另用仓库里的
  `shared/static/eve-static.json`，只引用稳定的名称（Jita、Naga、Perimeter 等）。改了词表或数据导致这两组失败时，
  先确认是预期的变化，再改用例。
- `style` 是浮窗样式 `OverlaySpanStyle` 的名字（小驼峰）：`ship`、`systemHigh`、`systemLow`、`systemNull`、
  `systemUnknown`、`clear`、`noVisual`、`slang`、`translated`。
- `highlight` 的边界规则：写法里不含汉字、假名、谚文时，前后不能紧挨字母或数字；汉字、假名、谚文不算字母
  （同 5.2 节切词的规则），所以中文译文里的 `去HED-GP了` 能标出 `HED-GP`。
- `prompt` 的原文处理：去首尾空白，每个换行（`\r\n` 算一个）换成一个空格，再截到 500 个字符（按字素计）。
