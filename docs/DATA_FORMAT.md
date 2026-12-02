# Chat Analyzer 交换格式 v1

将你获授权的聊天记录转为以下结构后，通过应用首页导入。QQ、微信原生数据库和客户端私有备份需要先用获授权的渠道取得可读记录，并根据实际样本完成转换。

## JSON v1

文件编码为 UTF-8，根字段为 `format_version`、`accounts`、`conversations` 和 `messages`。示例内容为虚构：

```json
{
  "format_version": 1,
  "accounts": [
    {"id": "account-a", "name": "测试账号", "platform": "qq"}
  ],
  "conversations": [
    {"id": "group-a", "account_id": "account-a", "platform": "qq", "name": "测试群", "kind": "group"}
  ],
  "messages": [
    {
      "id": "message-a",
      "source": "qq",
      "account_id": "account-a",
      "conversation_id": "group-a",
      "sender_id": "member-a",
      "sender_name": "小岚",
      "timestamp_ms": 1790000000000,
      "content": {"type": "text", "text": "周五验证测试版。"},
      "is_self": false
    }
  ]
}
```

- `platform` 和 `source` 支持 `qq`、`wechat`、`mock`。同一文件可包含多个平台、账号与会话。
- `kind` 采用 `group` 或 `direct`。会话须指向同平台的账号，消息须指向同平台且同账号的会话。
- `timestamp_ms` 是 UTC Unix 毫秒。可选 `reply_to` 是同会话的原消息 ID。可选 `is_self` 默认为 `false`。
- `content.type` 可为 `text`、`system`、`image`、`mixed` 或 `unsupported`。`text` 和 `system` 需要 `text`。`unsupported` 需要 `original_type`，这类记录可导入，筛选时会跳过。
- `image` 包含 `attachment` 和可选的 `caption`。`attachment.data_base64` 和 `attachment.thumbnail_base64` 都可省略，为不含 data URL 前缀的标准 Base64。缺失图片写成 `"attachment": {}`。
- `mixed.parts` 是按原始顺序排列的文字对象和图片对象。可参考 [内置样本](../fixtures/mock/sample.json) 的独立图片对象。
- ID 在各自作用域内须非空，最多 200 个 UTF-8 字节，且没有控制字符。同一消息 ID 重复时，保留文件中先出现的记录。未知的账号、会话或格式版本会返回明确错误。
- 单文件最多 48 MiB。图片解码支持 JPEG、PNG、WebP、GIF，GIF 取静态帧。单张源图最大 12 MiB、1600 万像素及最长边 10,000 像素；发送前最长边不超过 1536 像素，JPEG 不超过 1 MiB。不可读取的图片保留消息位置。

## SQLite v1

SQLite 交换文件包含一份完整 JSON v1，适合拥有 SQLite 文件传递流程的场景。使用 Python 3.10+ 将现有 JSON 封装成交换文件：

```sh
scripts/pack-exchange.py fixtures/mock/sample.json example.db
```

SQLite 使用 `application_id = 0x4348414E`，表结构为：

```sql
CREATE TABLE chat_analyzer_exchange (
    id INTEGER PRIMARY KEY,
    payload BLOB NOT NULL
);
```

`id = 1` 的 `payload` 是 UTF-8 JSON 字节。传递完整、独立、无 WAL 或回滚日志的交换快照。应用按只读快照读取，并校验 SQLite 格式标识和 JSON 数据。
