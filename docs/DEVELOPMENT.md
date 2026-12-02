# 构建、签名与测试

## 工具链

| 工具 | 版本 |
| --- | --- |
| Rust | 1.100.1，目标 `aarch64-linux-android` |
| cargo-ndk | 4.1.2 |
| JDK | 21 |
| Gradle Wrapper / AGP | 9.9.3 / 9.5.3 |
| Kotlin 插件 / Compose BOM | 2.4.21 / 2026.09.00 |
| Android SDK / Build Tools / NDK | 37.2 / 36.0.0 / 28.2.13676358 |
| Android minSdk / targetSdk | 29 / 36 |

在 macOS 或 Linux 的 Bash 中执行。将 `JAVA_HOME`、`ANDROID_HOME` 指向本机路径。Rust 和 Gradle 应用依赖分别由 `Cargo.lock` 和 `android/app/gradle.lockfile` 锁定。Gradle Wrapper 校验分发压缩包的 SHA-256。

```sh
rustup toolchain install 1.100.1 --profile minimal --component rustfmt,clippy
rustup target add aarch64-linux-android
cargo install cargo-ndk --version 4.1.2 --locked
sdkmanager 'platforms;android-37.2' 'build-tools;36.0.0' 'ndk;28.2.13676358' 'platform-tools'

scripts/build-android.sh debug
CHAT_ANALYZER_LOCAL_SIGNING=1 scripts/build-android.sh release
```

Release 脚本使用已生成的绑定和 ARM64 原生库，执行 ZIP 对齐、签名和验证。默认生成未签名产物；`CHAT_ANALYZER_LOCAL_SIGNING=1` 生成可侧载的预览版。该模式会在 Git 忽略目录 `.local/signing` 生成本机预览密钥。正式签名使用自己控制的现有 keystore，提供以下环境变量：

- `CHAT_ANALYZER_SIGNING_STORE`
- `CHAT_ANALYZER_SIGNING_ALIAS`
- `CHAT_ANALYZER_SIGNING_STORE_PASSWORD`
- `CHAT_ANALYZER_SIGNING_KEY_PASSWORD`

在同一分支更新依赖时，可执行 `cargo update` 和 `android/gradlew -p android :app:dependencies --write-locks`，然后重新执行构建和测试。Release 预览签名、某些宿主工具和配置会影响字节级复现；构建脚本锁定的是可再执行的构建流程与工具版本。

## 测试

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
android/gradlew -p android :app:assembleDebug :app:assembleDebugAndroidTest
```

在电脑启动仅监听回环地址的测试服务：

```sh
scripts/android-fixture-server.py --port 17890
```

使用 Android ARM64 模拟器时，应用可通过 `10.0.2.2` 访问宿主测试服务：

```sh
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
adb install -r android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
adb shell am instrument -w -r -e fixtureUrl http://10.0.2.2:17890/v1 \
  com.guzhengsvt.chatanalyzer.debug.test/androidx.test.runner.AndroidJUnitRunner
```

在 USB 真机上可先执行 `adb reverse tcp:17890 tcp:17890`，然后使用 `http://127.0.0.1:17890/v1`。要一并运行真实模型文字测试，可额外传入当前设备访问得到的本机测试端点和模型 ID，分别使用 `-e liveUrl URL` 和 `-e liveModel MODEL`。如果该端点也支持 Responses，可以附加 `-e liveResponses true`。

[GitHub Actions](../.github/workflows/android.yml) 在推送、PR 或手动触发时执行 Rust 检查和测试，构建 Release 预览 APK 及 Android 测试包。真机或模拟器的 instrumentation 联调由上述命令执行。
