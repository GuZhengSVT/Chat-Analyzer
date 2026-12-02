# 架构

应用在 Android 进程内运行。Kotlin 负责 Compose、Android 文件选择器、证书验证所需的网络环境适配、Keystore、图片显示、剪贴板和系统分享。UniFFI 绑定在构建时由 Rust 库元数据生成。Kotlin 将文件路径、配置和用户操作传给 Rust，通过句柄读取分页结果和任务状态。

```mermaid
flowchart LR
    User[Android 用户] --> Compose[Jetpack Compose]
    Compose --> SAF[系统文件选择器]
    Compose --> Vault[Android Keystore]
    Compose --> FFI[UniFFI]
    SAF --> FFI
    FFI --> Source[Rust 数据源]
    FFI --> Analysis[Rust 分析引擎]
    Source --> Analysis
    Analysis --> Media[模板与图片预处理]
    Analysis --> SQLite[应用 SQLite]
    Analysis --> HTTP[用户配置的模型 API]
```

| Rust crate | 职责 |
| --- | --- |
| analyzer-source | 平台、账号、会话、成员、消息、筛选、分页游标和数据源接口 |
| analyzer-source-import | 模拟数据、JSON v1 校验和只读 SQLite 交换快照 |
| analyzer-provider | Chat Completions / Responses 请求、模型列表、SSE、用量和接口错误 |
| analyzer-media | 原图或缩略图读取、大小限制、JPEG 重编码和图片预览 |
| analyzer-prompt | 内置提示词、固定变量替换和聊天数据边界 |
| analyzer-core | 稳定筛选、预览、分块、取消、渐进合并、摘要复用与费用 |
| analyzer-storage | 自有 SQLite、配置、模板、报告、增量游标和成功分块 |
| analyzer-ffi | Android 句柄、后台 Tokio 运行时和序列化边界 |

## 数据源与消息身份

系统文件选择器只授予用户所选文件的读取权限。Android 执行限量复制，Rust 解析后立即删除缓存副本。加载的原始记录驻留在本次应用会话，可在设置中卸载。导入文件上限为 48 MiB，消息筛选一次最多选取 20,000 条。导入适配器按时间建立内存索引并分页读取，原始大库的流式索引仍待引入真实数据适配器时实现。

平台、账号、会话与消息 ID 共同确定消息身份。命中筛选的记录先取最近 N 条，再按 UTC 毫秒时间正序排列，时间相同按稳定键排序。增量游标按筛选范围保存，包含时间及稳定键，可在同一毫秒内区分消息。

## 模型请求和任务

预览句柄锁定本次选中记录。模型调用分别编码文字和图片，确保图片位于原消息对应的位置。任务用近似 Token 和每请求最多 20 张图片规划分块，在条件允许时重叠一条消息。并发设为 1 至 4，默认 2。分析达到模型容量时分块，摘要递归合并。聊天、图片及已有模型报告保留在用户数据部分，模板及附加要求用独立的指令部分。

分析任务通过取消令牌停止排队工作和当前客户端请求。已经到达模型服务的请求可能仍在服务端执行或计费。成功分块摘要随请求指纹保存在 SQLite，失败后可显式复用。成功生成报告时，SQLite 以事务保存报告和游标并清除本次分块。设置可主动清理分块，中间摘要最长保留约 30 天并在下一次启动时清理。

Rust 通过 reqwest/rustls 保持 TLS 证书验证，禁用跨请求重定向。可显式开启本机和私有 IP 的 HTTP；系统默认网络和代理按 Android 环境适配。每次请求仅使用用户输入的模型和 API 地址。费用是按配置及接口 Usage 算出的估算。

## 保存与密钥

应用 SQLite 位于 Android 私有的免备份目录。默认保存提供商设置、提示词、报告、用量和增量位置；文本快照由用户单独勾选。原图和聊天导入文件不进入持久存储。API Key 与附加请求头独立使用 Android Keystore AES-GCM 加密，模型配置文件只包含非凭证字段。源数据库中的文件、WAL、凭证、私有目录及客户端的写入均无需访问。
