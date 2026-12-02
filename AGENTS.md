# Chat Analyzer

- 按 SPEC.md 的阶段推进。每次交付更新 TASKS.md 和 docs/COMPATIBILITY.md，只记录可复现的验证结果。
- Rust 负责数据格式、消息筛选、模型协议、分块、用量和 SQLite。Kotlin 负责 Compose、Storage Access Framework、Android Keystore 和系统分享。
- 读取用户明确选择的文件。QQ 和微信的原始数据库、客户端与登录资料均无需修改或采集。原生适配器须依据授权、脱敏、可验证的真实样本实现。
- CI 使用模拟记录。私人记录、密钥、签名密钥与设备导出不进入 Git。
- 新模块需执行对应测试。发布前执行 scripts/build-android.sh release 并验证产物的签名和 ABI。
