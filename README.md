# Chat Analyzer

Chat Analyzer 是 Android 本地聊天记录分析工具。它用 Rust 整理聊天消息，通过 Jetpack Compose 提供筛选、预览和报告界面。你确认发送后，应用才会把所选内容提交给自己配置的模型 API。

## 当前版本 0.1.3

- 支持 Android 10 及以上的 ARM64 设备。安装 `dist/Chat-Analyzer-0.1.3-arm64-preview.apk` 可体验预览版。
- 「读取本机 QQ / 微信原库」通过用户授权的 Root 会话只读取得快照，并在设备内用 SQLCipher 解密。QQ 9.3.85 和微信 8.0.80 的真实消息解析已在 Android 17 真机验证，单次载入最近 20,000 条记录。
- 内置模拟群聊和私聊。「导入聊天文件」优先打开原生 Android「文件」，在原生组件不可用时可回退到已安装的 MT 管理器。支持 Chat Analyzer JSON v1 或 SQLite v1 交换快照、QQBackup 结构化 SQLite 和已解密的微信 SQLite 快照。
- 支持 OpenAI Chat Completions、OpenAI Responses 和采用这两种协议的兼容服务。可以设置模型能力、流式输出、上下文长度、附加参数、代理与用量单价。
- 支持组合筛选、文本和图片预览、分块与合并、取消和重试、提示词管理、历史、用量、引用定位及报告导出。

## 开始使用

1. 在 Android 的文件管理器打开 APK，并按系统提示安装。用 ADB 安装时可执行 `adb install -r dist/Chat-Analyzer-0.1.3-arm64-preview.apk`。
2. 打开应用，在首页选择「读取本机 QQ / 微信原库」、「导入聊天文件」或「加载模拟数据」。样例位于 `fixtures/mock/sample.json`，模拟记录使用固定日期。
3. 选择会话、成员、时间和消息类型，点「预览消息」。勾选「图片」后，可以在消息卡片中打开图片。
4. 从预览页添加模型，或者进入「设置 → 模型提供商」。填写自己的 Base URL、模型 ID 和服务所需凭证。
5. 返回预览页，核对将发送的内容和服务地址后确认。结果可复制、分享或导出。若要在历史报告中回溯消息文本，应在发送前打开文本快照。

预览 APK 使用本地签名。Android 更新安装要求新旧包使用同一签名。GitHub Actions 的每次预览构建使用独立签名。自行分发长期升级的版本，请保留自己的发布签名。

- [完整安装与使用教程](docs/USER_GUIDE.md)
- [JSON 与 SQLite 交换格式](docs/DATA_FORMAT.md)
- [QQ / 微信兼容性与测试证据](docs/COMPATIBILITY.md)
- [架构说明](docs/ARCHITECTURE.md)
- [构建、签名与测试](docs/DEVELOPMENT.md)
- [阶段与剩余工作](TASKS.md)

## 从源码构建

预装 JDK 21、Rust 1.100.1、`cargo-ndk` 4.1.2、Android SDK Platform 37.2、Build Tools 36.0.0 和 NDK 28.2.13676358。本地 C 工具链、Make 和 Perl 用于编译 SQLCipher 和 OpenSSL。设置 `JAVA_HOME` 与 `ANDROID_HOME` 后执行：

```sh
rustup target add aarch64-linux-android
cargo test --locked --workspace
CHAT_ANALYZER_LOCAL_SIGNING=1 scripts/build-android.sh release
```
