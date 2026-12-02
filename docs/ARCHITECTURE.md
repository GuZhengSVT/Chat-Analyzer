# 架构

应用在 Android 进程内运行。Kotlin 负责 Compose、Android 文件选择器、证书验证所需的网络环境适配、Keystore、图片显示、剪贴板和系统分享。UniFFI 绑定在构建时由 Rust 库元数据生成。Kotlin 将文件路径、配置和用户操作传给 Rust，通过句柄读取分页结果和任务状态。

```mermaid
flowchart LR
    User[Android 用户] --> Compose[Jetpack Compose]
    Compose --> SAF[系统文件选择器]
    Compose --> Root[授权的 Root 只读文件访问]
    Compose --> Vault[Android Keystore]
    Compose --> FFI[UniFFI]
    SAF --> FFI
    Root --> FFI
    FFI --> Source[Rust 数据源]
    FFI --> Analysis[Rust 分析引擎]
    Command[CLI] --> Analysis
    Command --> SQLite
    Source --> Analysis
    Analysis --> Media[模板与图片预处理]
    Analysis --> SQLite[应用 SQLite]
    Analysis --> HTTP[用户配置的模型 API]
```

| Rust crate | 职责 |
| --- | --- |
| analyzer-source | 平台、账号、会话、成员、消息、筛选、分页游标和数据源接口 |
| analyzer-source-import | 模拟数据、JSON v1、SQLite 快照、本机原库 SQLCipher 与 QQ Protobuf 解析 |
| analyzer-provider | Chat Completions / Responses 请求、模型列表、SSE、用量和接口错误 |
| analyzer-media | 原图或缩略图读取、大小限制、JPEG 重编码和图片预览 |
| analyzer-prompt | 内置提示词、固定变量替换和聊天数据边界 |
| analyzer-core | 稳定筛选、预览、分块、取消、自然语言查询规划、渐进合并、摘要复用与费用 |
| analyzer-storage | 私有 SQLite 聊天库、命名覆盖、群聊收藏和会话置顶、配置、模板、报告、增量游标和成功分块 |
| analyzer-ffi | Android 句柄、后台 Tokio 运行时和序列化边界 |
| analyzer-cli | 共享 Rust 查询与分析接口、面向脚本的 JSON 结果 |

## 数据源与消息身份

导入优先启动原生 Android DocumentsUI，缺少可用组件时依次尝试 MT 管理器和系统解析的选择器。应用使用文件选择器返回的 `content://` URI 读取所选文件。Android 执行限量复制，Rust 解析后删除缓存副本。通过选择器导入的单文件上限为 48 MiB，消息筛选一次最多选取 20,000 条。

本机原库入口通过设备 Root 管理器的全局挂载命名空间取得只读访问。Kotlin 比较源库和 WAL 在复制前后的文件元数据，将加密快照暂存到应用私有缓存。Rust 使用 SQLCipher 解密、提取名称并分账号将结果和导入游标写入同一事务。原库和 WAL 各限 512 MiB。首次读取每库最近 20,000 条，后续从上次游标前一天开始扫，稳定消息键防止重复导入。缓存随导入完成或取消清除。

聊天正文、可用附件、账号和名称保存在应用私有的明文 SQLite。筛选按索引遍历消息，预览只装载命中条目。群聊清理的截止时间与删除在同一事务，后续导入会跳过相应旧群消息。应用内群名和成员备注通过独立的覆盖表保存。

平台、账号、会话与消息 ID 共同确定消息身份。命中筛选的记录先取最近 N 条，再按 UTC 毫秒时间正序排列，时间相同按稳定键排序。增量游标按筛选范围保存，包含时间及稳定键，可在同一毫秒内区分消息。

## 模型请求和任务

预览句柄锁定本次选中记录。模型调用分别编码文字和图片，确保图片位于原消息对应的位置。任务用近似 Token 和每请求最多 20 张图片规划分块，在条件允许时重叠一条消息。并发设为 1 至 4，默认 2。分析达到模型容量时分块，摘要递归合并。聊天、图片及已有模型报告保留在用户数据部分，模板及附加要求用独立的指令部分。

分析任务通过取消令牌停止排队工作和当前客户端请求。已经到达模型服务的请求可能仍在服务端执行或计费。成功分块摘要随请求指纹保存在 SQLite，失败后可显式复用。成功生成报告时，SQLite 以事务保存报告和游标并清除本次分块。设置可主动清理分块，中间摘要最长保留约 30 天并在下一次启动时清理。

Rust 通过 reqwest/rustls 保持 TLS 证书验证，禁用跨请求重定向。可显式开启本机和私有 IP 的 HTTP；系统默认网络和代理按 Android 环境适配。每次请求仅使用用户输入的模型和 API 地址。费用是按配置及接口 Usage 算出的估算。

## Agent 查询

Agent 使用当前用户配置的模型，把问题和会话上下文转换成结构化查询条件。Rust 在本地把名称匹配到平台、账号与会话的组合键，解析手机时区中的日期边界，校验条件并用聊天库索引筛选。聊天正文只进入随后生成答案的分析请求。用户要求查原话时直接返回本地查询页。已有分块、报告和取消流程用于 Agent 问答与收藏群总结。Android 通过 UniFFI 调用同一套 Rust 函数，CLI 从外部独立运行并以 JSON 返回结果。

## 保存与密钥

应用 SQLite 位于 Android 私有的免备份目录，保存聊天库、提供商设置、提示词、报告、用量和游标。报告里的文本快照由用户单独勾选，导入文件的临时副本在结束时清理。API Key 与附加请求头独立使用 Android Keystore AES-GCM 加密。原库识别读取消息库、WAL、名称资料及匹配账号所需的标识，原库口令不进入持久存储。
