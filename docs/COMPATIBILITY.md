# 数据源和 Android 兼容性

最后检查于 2026-12-03。

## 聊天数据源

| 数据入口 | 应用版本 | Android | 格式 | 文本 | 图片 | 实测状态 |
| --- | --- | --- | --- | --- | --- | --- |
| QQ NT 原生数据库 | QQ 9.3.85（16920） | Android 17 ARM64 | `nt_msg.db` 自定义文件头与 SQLCipher，合并读取有效 WAL | 真机解析 14,346 条非空正文 | 识别部分图片消息占位，缓存字节未关联 | 20,000 条记录，25 个会话，使用同库目录里可匹配账号的频道文件名 |
| 旧版 QQ 原生数据库 | 未取得版本样本 | 未记录 | 未取得样本 | 未验证 | 未验证 | 等待授权的可读样本和原消息对照 |
| 微信原生数据库 | 微信 8.0.80（3220） | Android 17 ARM64 | `EnMicroMsg.db` 与 WAL，使用 SQLCipher 兼容参数 | 真机解析 14,541 条非空正文 | 图片占位，缓存字节未关联 | 去重后 19,999 条记录，112 个会话，验证当前账号目录 |
| 微信私有备份 | 未取得版本样本 | 未记录 | 未取得样本 | 未验证 | 未验证 | 等待授权的可读样本和原消息对照 |
| 内置模拟记录 | Chat Analyzer v0.1.0、v0.1.1 | Android 16 ARM64 模拟器、Android 17 ARM64 真机 | 内置 JSON v1 | 已验证 | 已验证 | v0.1.1 真机在消息类型中选中「图片」后显示 7 条匹配消息，并成功渲染图片 |
| QQBackup 结构化 SQLite | 发布格式取自 `4b9d436` | macOS、Android 16 ARM64 模拟器、Android 17 ARM64 真机 | `nt_msg_export.db` 的独立 SQLite 快照 | 按上游表结构制作的模拟样本已验证 | 图片占位，无附件字节 | 真机验证文件导入、群聊筛选及正文预览，主机另验证 WAL 快照保留已提交内容 |
| 微信 Android 明文 SQLite | 解析字段参考 `wechat-dump` `be3009f` | macOS、Android 16 ARM64 模拟器、Android 17 ARM64 真机 | 已解密的 `message` 表，可选 `rcontact` | 按上游表结构制作的模拟样本已验证 | 图片占位，无附件字节 | 真机验证文件导入、群聊筛选、正文及联系人备注显示 |
| Chat Analyzer JSON v1 | 格式版本 1 | macOS Rust 测试 | UTF-8 JSON | 已验证 | 已验证 | 使用模拟记录验证格式及模型流程 |
| Chat Analyzer SQLite v1 | 格式版本 1 | macOS Rust 测试 | 自有只读交换格式 | 已验证 | 已验证 | 模拟文件验证，原数据库字节不变 |

应用的原生数据测试格式需要按实际 QQ / 微信版本验证。Android 对其他应用私有内部存储实施沙箱限制。腾讯公开的 WCDB 提供 SQLCipher 加密能力；这项资料无法说明特定微信版本的文件、密钥或表结构。SQLite 的 WAL 可能包含主文件之外的已提交记录，样本应是授权取得、可独立读取的一致快照。

获得原生适配测试资料时，应记录客户端版本和版本号、Android API 及 ABI、快照取得方式、已脱敏的消息与图片客户端对照。只声明通过验证的版本和内容类型。

### 上游项目与接入方式

应用按照公开文档独立实现 Rust 读取器。QQ 原库的离线参数和 Protobuf 字段来自 QQBackup，微信原库的 SQLCipher 参数参考 The-Aries 的 Android 工具，消息与联系人字段参考 `wechat-dump`。原库入口只读复制加密数据库和 WAL 至应用缓存，解密与解析都在设备内完成。

- [QQBackup Android 离线解密文档](https://github.com/QQBackup/QQDecrypt/blob/4cc0912c92dcb1edcc799127e56178c60a7b7cdc/docs/decrypt/extract/NTQQ%20(Android).md)
- [QQBackup 原库 Protobuf 定义](https://github.com/QQBackup/nt_msg_db_util/blob/4b9d436a8a39529b5f9f34234fe8400c16c7a5d7/msgdb/proto/c2c_40800.proto)
- [The-Aries 的 Android 微信离线解析工具](https://github.com/The-Aries/wechat-windows-to-mac/blob/a05b25c890be357c294eb6552ff0ff23c721df6a/tools/decrypt_android_enmicromsg.py)
- [QQBackup 结构化导出](https://github.com/QQBackup/nt_msg_db_util/tree/4b9d436a8a39529b5f9f34234fe8400c16c7a5d7)
- [wechat-dump](https://github.com/ppwwyyxx/wechat-dump/tree/be3009fbd24a26e4c9f4dfbd498f6e56ef4831e6)
- [QQBackup 群资料表](https://github.com/QQBackup/QQDecrypt/blob/4cc0912c92dcb1edcc799127e56178c60a7b7cdc/docs/database/db_file_analysis/group_info/index.md)
- [WeKit 微信群成员显示名字段](https://github.com/Ujhhgtg/WeKit/blob/b51532bf3427348af824d7d704e55081fac9ca55/app/src/main/java/dev/ujhhgtg/wekit/features/api/net/models/protobuf/ChatRoomDataProto.kt)

### 2026-12-02 真机只读定位

设备为 REDMI K80 Ultra，HyperOS 4.0、Android 17（API 37）、ARM64。无线 ADB 的普通 shell 对两款应用的私有目录均返回权限不足。使用设备已授权的 Root 会话检查目录、数据库首 16 字节及 WAL 存在状态。设备的 `/data` 以 `noatime` 挂载。

| 类型 | 真机观察到的路径 |
| --- | --- |
| QQ NT 消息库 | `/data/user/0/com.tencent.mobileqq/databases/nt_db/nt_qq_<账号目录>/nt_msg.db` |
| QQ 图片缓存 | `/storage/emulated/0/Android/data/com.tencent.mobileqq/Tencent/MobileQQ/chatpic/chatimg/` |
| 微信消息库 | `/data/user/0/com.tencent.mm/MicroMsg/<账号目录>/EnMicroMsg.db` |
| 微信图片目录 | `/data/user/0/com.tencent.mm/MicroMsg/<账号目录>/image2/` |

同批检查的 QQ 消息搜索索引也使用自定义文件头。微信的 `CommonOneMicroMsg.db` 有标准 SQLite 文件头，在 Mac 内存中仅解析第一页 schema，观察到 `VoiceRemindInfo` 表和 `voiceRemindFileNameIndex` 索引。微信的 `FTS5IndexMicroMsg_encrypt.db` 为非标准 SQLite 头。这些辅助库未作为消息源。

- [Android 内部存储与沙箱](https://developer.android.com/privacy-and-security/risks/sensitive-data-external-storage)
- [腾讯 WCDB](https://github.com/tencent/wcdb)
- [SQLite WAL](https://sqlite.org/wal.html)

## Android 与模型

| 验收项 | 环境 | 状态 |
| --- | --- | --- |
| Android 16 ARM64 | SDK 模拟器 API 36 | 5 项 instrumentation 通过，包括 Compose 配置、确认发送、报告、图片预览和 Keystore |
| Android 10 ARM64 | 最低 API 29 | 包 manifest 和本地构建最低版本为 API 29；安装回归待测 |
| Android 17 ARM64 真机 | REDMI K80 Ultra，HyperOS 4.0，API 37 | 通过无线 ADB 从 0.1.0 原位升级到 0.1.1，安装包 SHA-256 与交付物一致。两种合成 SQLite 快照均通过系统文件选择器导入，每份两条消息，选「群聊」后仅显示预期的一条群聊正文。导入前后快照 SHA-256 一致 |
| 16 KiB 页兼容 | APK 静态验证 | ZIP 对齐及 APK 中三种 ARM64 原生库的 0x4000 ELF LOAD 对齐通过 |
| 模型图文协议 | Android 16 模拟器与本地确定性测试服务 | Chat Completions、Responses SSE、图文格式及 Usage 已验证 |
| 实际文字生成 | 本机 llama.cpp b12757 和 Qwen2.5-0.5B-Instruct Q4_K_M | 通过两种 OpenAI 兼容端点的流式生成，并得到输出 Token 用量 |
| Release APK 0.1.1 | Android 16 ARM64 模拟器 | 已安装、启动；包体积 31,512,237 字节；两种格式通过 Android UniFFI 导入测试；微信测试快照通过签名包的系统文件选择器导入并显示正文 |
| Release APK 0.1.2 文件选择器 | REDMI K80 Ultra，Android 17，HyperOS 4.0 | 无线原位升级，APK SHA-256 一致。点「导入聊天文件」打开 `com.google.android.documentsui` 的 `PickActivity`。同机已安装 MT 管理器，未触发备用路径 |
| 0.1.2 真实 QQ 和微信数据 | 同一台 Android 17 真机 | 只读检查实际 `nt_msg.db` 和 `EnMicroMsg.db` 的文件头，分别为 QQ NT 自定义头和非标准 SQLite 头。共享存储未找到常见命名的聊天导出，`Download`、`Documents` 未找到可导入快照。尚未完成真实消息正文测试 |
| 0.1.3 本机原库处理 | 同一台 Android 17 真机 | 无线升级签名包后，在 KernelSU 授权 Chat Analyzer，从应用内分别选择 QQ、微信真实原库。确认载入 20,000 和 19,999 条，各生成 500 条文本消息预览。与 APK 共用 Rust 解析器的 ARM64 检查程序另核对非空正文条数。临时加密缓存已清理 |
| 0.1.4 群名和成员名 | 同一台 Android 17 真机，只读原库样本 | QQ 样本 22 个群中 21 个有名称，1,088 个群聊发言身份中 1,066 个有可用显示名。微信样本 19 个群均有名称，110 个发言身份中 109 个有显示名。其余位置使用不包含原始号码的显示占位，可在本地覆盖 |
| 0.1.4 一键同步 | 同一台 Android 17 真机，ARM64 Release APK | 首页首次同步 40,097 条。重启后本地库仍为 40,097 条，再次同步新增 0 条，两次均无来源错误。「使用当前数据」生成 500 条真实文本消息预览 |
| 0.1.4 原库增量逻辑 | 同一台 Android 17 真机，ARM64 检查程序 | 两份真实原库分别首次写入 20,000 和 19,999 条，按同一游标重读均新增 0 条，各输出 500 条文本预览。检查使用内存 SQLite，未删除用户应用数据 |
| 0.1.4 聊天库与设置 | macOS Rust 和 Android 16 ARM64 模拟器 | SQLite 文件重开、重复导入、截止线清理、报告批量删除、模板入口、精简摘要通过测试。模拟器重启后确认自动同步开关生效。签名 APK 经系统文件选择器导入测试资料，重启后保留数据，并从设置清空该测试库 |
| 0.1.5 推理等级 | Rust HTTP 集成测试 | Chat Completions 发送 `reasoning_effort`，Responses 发送 `reasoning.effort`。测试覆盖默认省略及旧配置保留 |
| 0.1.5 Agent 与收藏 | Android 16 ARM64 模拟器、确定性本地接口 | 从首页启动收藏群总结。Agent 根据同一问题查询两种来源，测试服务校验收到 QQ、微信昨天的各一条文本以及正确的推理等级 |
| 0.1.5 Android Release | REDMI K80 Ultra，Android 17，HyperOS 4.0 | 无线原位升级，APK SHA-256 与本机构建一致。读取已有 24,044 条消息的聊天库，验证会话折叠、置顶与收藏入口和 Agent 输入。Agent 模型请求使用模拟器的测试聊天记录验收 |
| 0.1.5 公开发行 | Android ARM64 Release | 正式版使用与 0.1.5 本地预览相同的签名证书，包含项目 MIT 许可及依赖声明。上表中的运行验证来自此前构建 |
| 0.1.5 Rust CLI | macOS ARM64 | 本地导入、按指定会话筛选、输出 JSON 和跨进程读取收藏与置顶通过集成测试 |
| 性能指标 | 中端真机 | 冷启动、查询和 PSS 的规格目标待实测 |

0.1.1 的真机导入测试使用 [SQLite 测试中的表结构](../crates/analyzer-source-import/tests/sqlite_snapshots.rs)，每份快照各放一条私聊和群聊文本。0.1.3 真机验收使用实际安装的聊天客户端原库及 WAL。复现时，在「读取本机 QQ / 微信原库」中选择目标库，进入「新建分析」后保持默认筛选，点「预览消息」。验收仅记录统计信息。

真实推理使用应用内置的模拟文本。图文联调使用能检查图片顺序、编码格式和请求结构的确定性测试接口，实际视觉模型的识别质量未纳入本次测试。

- [llama.cpp b12757](https://github.com/ggml-org/llama.cpp/releases/tag/b12757)
- [Qwen2.5-0.5B-Instruct-GGUF](https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF)
