# 数据源和 Android 兼容性

最后检查于 2026-12-02。

## 聊天数据源

| 数据入口 | 应用版本 | Android | 格式 | 文本 | 图片 | 实测状态 |
| --- | --- | --- | --- | --- | --- | --- |
| QQ NT 原生数据库 | 未取得版本样本 | 未记录 | 未取得样本 | 未验证 | 未验证 | 等待授权的可读样本和原消息对照 |
| 旧版 QQ 原生数据库 | 未取得版本样本 | 未记录 | 未取得样本 | 未验证 | 未验证 | 等待授权的可读样本和原消息对照 |
| 微信原生数据库及私有备份 | 未取得版本样本 | 未记录 | 未取得样本 | 未验证 | 未验证 | 等待授权的可读样本和原消息对照 |
| 内置模拟记录 | Chat Analyzer v0.1.0 | Android 16 ARM64 模拟器 | 内置 JSON v1 | 已验证 | 已验证 | 安装后可展示并预览图片 |
| Chat Analyzer JSON v1 | 格式版本 1 | macOS Rust 测试 | UTF-8 JSON | 已验证 | 已验证 | 使用模拟记录验证格式及模型流程 |
| Chat Analyzer SQLite v1 | 格式版本 1 | macOS Rust 测试 | 自有只读交换格式 | 已验证 | 已验证 | 模拟文件验证，原数据库字节不变 |

应用的原生数据测试格式需要按实际 QQ / 微信版本验证。Android 对其他应用私有内部存储实施沙箱限制。腾讯公开的 WCDB 提供 SQLCipher 加密能力；这项资料无法说明特定微信版本的文件、密钥或表结构。SQLite 的 WAL 可能包含主文件之外的已提交记录，样本应是授权取得、可独立读取的一致快照。

获得原生适配测试资料时，应记录客户端版本和版本号、Android API 及 ABI、快照取得方式、已脱敏的消息与图片客户端对照。只声明通过验证的版本和内容类型。

- [Android 内部存储与沙箱](https://developer.android.com/privacy-and-security/risks/sensitive-data-external-storage)
- [腾讯 WCDB](https://github.com/tencent/wcdb)
- [SQLite WAL](https://sqlite.org/wal.html)

## Android 与模型

| 验收项 | 环境 | 状态 |
| --- | --- | --- |
| Android 16 ARM64 | SDK 模拟器 API 36 | 5 项 instrumentation 通过，包括 Compose 配置、确认发送、报告、图片预览和 Keystore |
| Android 10 ARM64 | 最低 API 29 | 包 manifest 和本地构建最低版本为 API 29；安装回归待测 |
| Android 真机 | 未连入 | 待测 |
| 16 KiB 页兼容 | APK 静态验证 | ZIP 对齐及 APK 中三种 ARM64 原生库的 0x4000 ELF LOAD 对齐通过 |
| 模型图文协议 | Android 16 模拟器与本地确定性测试服务 | Chat Completions、Responses SSE、图文格式及 Usage 已验证 |
| 实际文字生成 | 本机 llama.cpp b12757 和 Qwen2.5-0.5B-Instruct Q4_K_M | 通过两种 OpenAI 兼容端点的流式生成，并得到输出 Token 用量 |
| Release APK | Android 16 ARM64 模拟器 | 预览签名包已安装并完成冷启动，大小 31,446,701 字节 |
| 性能指标 | 中端真机 | 冷启动、查询和 PSS 的规格目标待实测 |


真实推理使用应用内置的模拟文本。图文联调使用能检查图片顺序、编码格式和请求结构的确定性测试接口，实际视觉模型的识别质量未纳入本次测试。

- [llama.cpp b12757](https://github.com/ggml-org/llama.cpp/releases/tag/b12757)
- [Qwen2.5-0.5B-Instruct-GGUF](https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF)
