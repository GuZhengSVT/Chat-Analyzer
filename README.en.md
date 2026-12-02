# Chat Analyzer

[简体中文](README.md)

Chat Analyzer is an Android app for working with local chat history. Import QQ or WeChat records you are authorized to access, filter messages, and use a model you configure to answer questions, summarize discussions, or analyze images. Rust handles data and model requests. Kotlin and Jetpack Compose provide the Android interface.

**0.1.5 stable** · **Android 10+ / ARM64** · **MIT**

[Download the APK](https://github.com/GuZhengSVT/Chat-Analyzer/releases/download/v0.1.5/Chat-Analyzer-0.1.5-arm64.apk) · [Release notes](https://github.com/GuZhengSVT/Chat-Analyzer/releases/tag/v0.1.5) · [User guide (Chinese)](docs/USER_GUIDE.md)

## Features

- **Import chat history.** With root access granted by the device owner, read supported QQ NT and WeChat databases in place and sync new messages without duplicates. The Android file picker can also import readable SQLite snapshots and Chat Analyzer JSON files.
- **Filter and preview.** Select messages by platform, account, conversation, sender, time range, and keywords. Preview text and imported images before sending them for analysis.
- **Favorites, pins, and Agent.** Favorite groups for one-tap summaries of their last 24 hours of text. Pin group or direct chats. Ask Agent to search QQ and WeChat, summarize conversations, find original messages, or answer follow-up questions.
- **Configurable models.** Use OpenAI Chat Completions, Responses, or a compatible endpoint. Configure reasoning effort, streaming, proxies, prompt templates, and token prices.
- **Local storage and CLI.** The app stores chats, reports, and settings on the device. Android Keystore protects API credentials. The Rust CLI imports, queries, and analyzes chats with JSON output.

The [compatibility matrix](docs/COMPATIBILITY.md) records verified chat app versions and image support. Analysis sends the selected text, images, or Agent questions to the model service you choose when you initiate the request.

## Get started

1. Install the APK. Import a file from Home or read supported QQ and WeChat databases on the device.
2. Open Settings, then Models and Analysis. Add your model endpoint, model ID, and any required credentials.
3. Open the current library to filter and preview messages, or ask a question in Agent.

## Build from source

Use JDK 21, Rust 1.100.1, cargo-ndk 4.1.2, Android SDK 37.2, Build Tools 36.0.0, and NDK 28.2.13676358. Set `JAVA_HOME` and `ANDROID_HOME`, then run the commands below. See the [build guide](docs/DEVELOPMENT.md) for signing configuration.

```sh
rustup target add aarch64-linux-android
scripts/build-android.sh release
cargo build --locked --release -p analyzer-cli
```

[Architecture](docs/ARCHITECTURE.md) · [Exchange formats](docs/DATA_FORMAT.md) · [Development status](TASKS.md)

## Projects referenced

These projects document formats or read methods used as references for Chat Analyzer’s Rust adapters.

| Project | Reference used |
| --- | --- |
| [QQBackup / QQDecrypt](https://github.com/QQBackup/QQDecrypt) | Android QQ NT database container, offline decryption parameters, and group and member metadata fields |
| [QQBackup / nt_msg_db_util](https://github.com/QQBackup/nt_msg_db_util) | QQ message Protobuf fields and the readable SQLite export format |
| [ppwwyyxx / wechat-dump](https://github.com/ppwwyyxx/wechat-dump) | Message and contact tables in readable Android WeChat databases |
| [The-Aries / wechat-windows-to-mac](https://github.com/The-Aries/wechat-windows-to-mac) | Offline SQLCipher parameters for Android WeChat’s `EnMicroMsg.db` |
| [Ujhhgtg / WeKit](https://github.com/Ujhhgtg/WeKit) | Group member display-name fields in WeChat’s `roomdata` Protobuf |

The [compatibility matrix](docs/COMPATIBILITY.md) links to the source revisions used. Chat Analyzer is distributed under the [MIT License](LICENSE). Third-party components retain their [respective licenses](android/app/src/main/assets/licenses/).
