# Chat Analyzer

[English](README.en.md)

Chat Analyzer 是 Android 上的本地聊天记录分析工具。它可以导入你有权访问的 QQ 和微信记录，筛选消息，再用你配置的模型查询、总结或分析图片。应用用 Rust 处理数据和模型请求，用 Kotlin 和 Jetpack Compose 渲染界面。

**0.1.5 正式版** · **Android 10+ / ARM64** · **MIT**

[下载 APK](https://github.com/GuZhengSVT/Chat-Analyzer/releases/download/v0.1.5/Chat-Analyzer-0.1.5-arm64.apk) · [发布说明](https://github.com/GuZhengSVT/Chat-Analyzer/releases/tag/v0.1.5) · [安装与使用](docs/USER_GUIDE.md)

## 功能

- **读取聊天记录**。已授权 Root 的设备可只读同步本机 QQ NT 和微信原库，后续同步增量去重。也可选取可读 SQLite 快照或 Chat Analyzer JSON 文件，通过系统文件选择器导入。
- **筛选与预览**。按平台、账号、会话、成员、时间和关键词选取消息，发送前可查看文字和已导入的图片。
- **收藏、置顶与 Agent**。收藏群聊可以在首页一键总结最近 24 小时的文字。群聊和私聊都可置顶。Agent 支持跨 QQ 和微信查询、总结、查原话和追问。
- **自定义模型**。支持 OpenAI Chat Completions、Responses 及兼容服务，可配置推理等级、流式输出、代理、提示词和费用单价。
- **本地存储与命令行**。聊天库、报告与设置保存在设备上，API 密钥由 Android Keystore 保护。Rust CLI 提供 JSON 接口，可导入、查询和分析聊天记录。

原库版本与图片支持范围见[兼容性清单](docs/COMPATIBILITY.md)。聊天正文、图片和 Agent 问题会在你发起相应请求时提交到所选模型服务。

## 开始使用

1. 安装 APK，在首页导入文件或点击「读取本机 QQ / 微信原库」。
2. 在「设置 → 模型与分析 → 模型提供商」填写服务地址、模型 ID 和所需凭证。
3. 点「使用当前数据」筛选和预览，也可以直接在「Agent」提问。

## 从源码构建

使用 JDK 21、Rust 1.100.1、cargo-ndk 4.1.2、Android SDK 37.2、Build Tools 36.0.0 和 NDK 28.2.13676358。设置 `JAVA_HOME` 和 `ANDROID_HOME` 后执行以下命令。签名参数见[构建说明](docs/DEVELOPMENT.md)。

```sh
rustup target add aarch64-linux-android
scripts/build-android.sh release
cargo build --locked --release -p analyzer-cli
```

[架构](docs/ARCHITECTURE.md) · [交换格式](docs/DATA_FORMAT.md) · [开发进度](TASKS.md)

## 参考项目

以下项目提供了格式和读取方法的参考。Chat Analyzer 的适配器用 Rust 实现。

| 项目 | 参考内容 |
| --- | --- |
| [QQBackup / QQDecrypt](https://github.com/QQBackup/QQDecrypt) | Android QQ NT 数据库容器、离线解密参数，以及群和成员的资料字段 |
| [QQBackup / nt_msg_db_util](https://github.com/QQBackup/nt_msg_db_util) | QQ 消息 Protobuf 字段及明文 SQLite 导出格式 |
| [ppwwyyxx / wechat-dump](https://github.com/ppwwyyxx/wechat-dump) | 微信 Android 明文库的消息、联系人表结构 |
| [The-Aries / wechat-windows-to-mac](https://github.com/The-Aries/wechat-windows-to-mac) | Android 微信 `EnMicroMsg.db` 的离线 SQLCipher 参数 |
| [Ujhhgtg / WeKit](https://github.com/Ujhhgtg/WeKit) | 微信群成员昵称在 `roomdata` Protobuf 中的字段 |

具体参考版本见[兼容性清单](docs/COMPATIBILITY.md)。项目源码使用 [MIT 协议](LICENSE)。第三方组件遵循各自的[许可](android/app/src/main/assets/licenses/)。
