package com.guzhengsvt.chatanalyzer

import android.content.Intent
import android.database.sqlite.SQLiteDatabase
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.printToString
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.guzhengsvt.chatanalyzer.rust.Engine
import java.io.File
import java.nio.file.Files
import java.util.UUID
import java.time.Instant
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TestRule
import org.junit.runner.RunWith
import org.junit.runners.model.Statement

@RunWith(AndroidJUnit4::class)
class AnalyzerAndroidTest {
    @get:Rule(order = 0)
    val seed = TestRule { base, description ->
        object : Statement() {
            override fun evaluate() {
                if (description.methodName in setOf("opensLibraryPreviewAndDisplaysImage", "confirmsAndAnalyzesFromTheComposeFlow", "editsGroupDisplayNames")) {
                    val test = InstrumentationRegistry.getInstrumentation()
                    val context = test.targetContext
                    val file = File.createTempFile("android-test-", ".json", context.cacheDir)
                    try {
                        test.context.assets.open("sample.json").use { input -> file.outputStream().use { input.copyTo(it) } }
                        Engine(File(context.noBackupFilesDir, "chat_analyzer.sqlite3").absolutePath).use { it.saveChatFile(file.absolutePath, null) }
                    } finally { file.delete() }
                }
                if (description.methodName == "agentQueriesBothPlatformsAndSummarizesFavorite") {
                    val test = InstrumentationRegistry.getInstrumentation()
                    val url = InstrumentationRegistry.getArguments().getString("fixtureUrl")
                    assumeTrue("Requires local fixture endpoint", !url.isNullOrBlank())
                    val context = test.targetContext
                    val db = File(context.noBackupFilesDir, "chat_analyzer.sqlite3")
                    val profileId = "agent-instrumentation"
                    val file = File.createTempFile("agent-fixture-", ".json", context.cacheDir)
                    try {
                        file.writeText(agentFixture())
                        Engine(db.absolutePath).use {
                            it.saveChatFile(file.absolutePath, null)
                            it.saveProfile(codec.encodeToString(Profile(
                                id = profileId, name = "Agent 测试模型", baseUrl = url!!, model = "android-agent-fixture",
                                allowLanHttp = true, reasoningEffort = "medium",
                            )))
                        }
                        Vault(context).write(profileId, Credential("fixture-key"))
                        base.evaluate()
                    } finally {
                        file.delete()
                        Vault(context).delete(profileId)
                        Engine(db.absolutePath).use { engine ->
                            codec.decodeFromString<List<Report>>(engine.history()).filter { it.model == "android-agent-fixture" }
                                .forEach { engine.deleteReport(it.id) }
                            engine.deleteProfile(profileId)
                        }
                        SQLiteDatabase.openDatabase(db.absolutePath, null, SQLiteDatabase.OPEN_READWRITE).use {
                            it.execSQL("PRAGMA foreign_keys = ON")
                            it.execSQL("DELETE FROM chat_preferences WHERE account='agent-instrumentation'")
                            it.execSQL("DELETE FROM chat_accounts WHERE account='agent-instrumentation'")
                        }
                    }
                } else base.evaluate()
            }
        }
    }
    @get:Rule(order = 1) val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun prefersNativeAndroidDocumentPicker() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val intents = chatFilePickerIntents(context.packageManager)
        val first = intents.first()
        assertTrue(first.component?.packageName in setOf("com.android.documentsui", "com.google.android.documentsui"))
        assertEquals(Intent.ACTION_OPEN_DOCUMENT, first.action)
        assertTrue(first.hasCategory(Intent.CATEGORY_OPENABLE))
        assertEquals("*/*", first.type)
        assertNull(intents.last().component)
        assertEquals(Intent.ACTION_OPEN_DOCUMENT, intents.last().action)
    }

    @Test
    fun showsSecondLevelSettingsAndKeepsAutoImportOptIn() {
        compose.onNodeWithText("加载模拟数据").assertDoesNotExist()
        compose.onNodeWithText("模板").assertDoesNotExist()
        compose.onNodeWithText("读取本机 QQ / 微信原库").assertIsDisplayed()
        compose.onNodeWithText("使用当前数据").assertIsDisplayed()
        compose.onNodeWithText("导入聊天文件").assertIsDisplayed()
        tap("设置")
        tap("提示词模板")
        compose.onNodeWithText("通用聊天总结").assertIsDisplayed()
        tap("返回")
        tap("导入与数据")
        val auto = compose.onNodeWithText("启动时自动读取本机原库")
        auto.assertIsOff().performClick()
        tap("取消")
        auto.assertIsOff().performClick()
        compose.onNodeWithText("开启").performClick()
        compose.waitUntil(5_000) { compose.onAllNodesWithText("启动时自动读取本机原库").fetchSemanticsNodes().size == 1 }
        auto.assertIsOn().performClick()
        tap("删除七天前的群聊消息")
        compose.onNodeWithText("确认删除").assertIsDisplayed()
        compose.onNodeWithText("取消").performClick()
        tap("删除全部分析报告")
        compose.onNodeWithText("确认删除").assertIsDisplayed()
        compose.onNodeWithText("取消").performClick()
    }

    @Test
    fun opensLibraryPreviewAndDisplaysImage() {
        await("本地聊天库", partial = true)
        tap("使用当前数据")
        compose.waitUntil(10_000) { compose.onAllNodesWithText("新建分析").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("图片").performScrollTo().performClick()
        compose.onNodeWithText("预览消息").performScrollTo().performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithText("消息预览").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("7 条消息", substring = true).assertIsDisplayed()
        compose.onNodeWithText("查看图片 1").performScrollTo().performClick()
        compose.waitUntil(10_000) { compose.onAllNodesWithText("消息图片").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("关闭").assertIsDisplayed().performClick()
        compose.onNodeWithText("ARM64 APK", substring = true).performScrollTo().assertIsDisplayed()
    }

    @Test
    fun editsGroupDisplayNames() {
        await("本地聊天库", partial = true)
        tap("使用当前数据")
        tap("群聊")
        tap("测试版发布讨论", partial = true)
        tap("修改群名称")
        compose.onNodeWithText("自定义群名称").assertIsDisplayed()
        compose.onNodeWithText("恢复原名").performClick()
        tap("群成员备注")
        compose.onNodeWithText("选择群成员").assertIsDisplayed()
        compose.onNodeWithText("取消").performClick()
    }

    @Test
    fun agentQueriesBothPlatformsAndSummarizesFavorite() {
        await("本地聊天库", partial = true)
        tap("使用当前数据")
        await("新建分析")
        compose.onNodeWithText("展开其余", substring = true).performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("315寝室 · QQ").performScrollTo().performClick()
        tap("置顶会话")
        await("取消置顶")
        tap("收藏群聊")
        await("取消收藏")
        tap("返回")
        tap("总结")
        await("收藏总结通过", partial = true)
        tap("返回")
        compose.onNodeWithText("Agent").performClick()
        compose.onNodeWithText("询问聊天记录").performTextInput("315昨天聊了什么")
        compose.onNodeWithText("发送").performClick()
        try {
            await("双平台昨天总结通过", partial = true)
        } catch (error: androidx.compose.ui.test.ComposeTimeoutException) {
            throw AssertionError(compose.onRoot().printToString(), error)
        }
        compose.onNodeWithText("微信 · 315宿舍群", substring = true).assertExists()
        compose.onNodeWithText("QQ · 315寝室", substring = true).assertExists()
    }

    private fun agentFixture(): String {
        val now = Instant.now().toEpochMilli()
        val yesterday = LocalDate.now().minusDays(1).atTime(LocalTime.NOON).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()
        val accounts = JSONArray()
        val rooms = JSONArray()
        val messages = JSONArray()
        for (platform in listOf("qq", "wechat")) {
            accounts.put(JSONObject().put("platform", platform).put("id", "agent-instrumentation").put("name", "测试账号"))
        }
        val added = mutableSetOf<Pair<String, String>>()
        fun add(platform: String, id: String, name: String, timestamp: Long, text: String) {
            if (added.add(platform to id)) {
                rooms.put(JSONObject().put("platform", platform).put("id", id).put("name", name)
                    .put("kind", "group").put("account_id", "agent-instrumentation"))
            }
            messages.put(JSONObject().put("source", platform).put("id", "row-${messages.length()}")
                .put("account_id", "agent-instrumentation").put("conversation_id", id)
                .put("sender_id", "sample").put("sender_name", "测试群成员").put("timestamp_ms", timestamp)
                .put("content", JSONObject().put("type", "text").put("text", text)))
        }
        add("qq", "qq315", "315寝室", now, "QQ快捷验证")
        add("qq", "qq315", "315寝室", yesterday, "QQ昨天测试标记")
        add("wechat", "wx315", "315宿舍群", yesterday, "微信昨天测试标记")
        for (n in 1..7) add("qq", "other$n", "其他群 $n", now - (1_000_000L * n), "其他群测试标记")
        return JSONObject().put("format_version", 1).put("accounts", accounts)
            .put("conversations", rooms).put("messages", messages).toString()
    }

    @Test
    fun importsQqAndWechatSnapshotsThroughUniFfi() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val wechat = listOf(
            "CREATE TABLE message (msgSvrId INTEGER, type INTEGER, isSend INTEGER, createTime INTEGER, talker TEXT, content TEXT)",
            "INSERT INTO message VALUES (41, 1, 0, 1790000000000, 'test', '微信导入验证')",
        )
        val qq = listOf(
            "CREATE TABLE c2c_messages (msg_id INTEGER, timestamp INTEGER, direction INTEGER, sender_uid TEXT, sender_qq INTEGER, peer_uid TEXT, peer_qq INTEGER, msg_type INTEGER, text TEXT, content TEXT)",
            "CREATE TABLE group_messages (msg_id INTEGER, timestamp INTEGER, direction INTEGER, sender_uid TEXT, sender_qq INTEGER, group_id TEXT, group_qq INTEGER, msg_type INTEGER, text TEXT, content TEXT)",
            "INSERT INTO c2c_messages VALUES (41, 1790000000, 1, 'sender', 10001, 'test', 10002, 2, 'QQ导入验证', NULL)",
        )
        for ((platform, expected, sql) in listOf(
            Triple("wechat", "微信导入验证", wechat), Triple("qq", "QQ导入验证", qq),
        )) {
            val directory = Files.createTempDirectory(context.cacheDir.toPath(), "format-test-").toFile()
            val file = File(directory, "snapshot.db")
            try {
                SQLiteDatabase.openOrCreateDatabase(File(directory, "working.db"), null).use { db ->
                    sql.forEach { db.execSQL(it) }
                    db.execSQL("VACUUM INTO ?", arrayOf(file.absolutePath))
                }
                val original = file.readBytes()
                withEngine { engine ->
                    engine.importFile(file.absolutePath).use { source ->
                        val index = codec.decodeFromString<SourceIndex>(source.index("[]"))
                        assertEquals(platform, index.accounts.single().platform)
                        source.prepare(codec.encodeToString(Query())).use { preview ->
                            val row = codec.decodeFromString<List<Row>>(preview.page(0u)).single()
                            assertEquals(expected, row.text)
                        }
                    }
                }
                assertArrayEquals(original, file.readBytes())
            } finally { directory.deleteRecursively() }
        }
    }

    @Test
    fun keystoreEncryptsCredentialsAndConfigExcludesThem() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val id = UUID.randomUUID().toString()
        val vault = Vault(context)
        val auth = Credential("fixture-test-api-key", mapOf("X-Secret" to "fixture-header"))
        try {
            vault.write(id, auth)
            assertEquals(auth, vault.read(id))
            val file = File(context.noBackupFilesDir, "model-credentials/$id")
            val raw = file.readBytes().decodeToString()
            assertFalse(raw.contains("fixture-test-api-key"))
            assertFalse(raw.contains("fixture-header"))
            withEngine { engine ->
                val profile = Profile(id = id, name = "测试", model = "fixture", baseUrl = "https://example.com/v1")
                engine.saveProfile(codec.encodeToString(profile))
                assertEquals(profile, codec.decodeFromString<List<Profile>>(engine.profiles()).single())
                assertFalse(engine.profiles().contains("fixture-test-api-key"))
            }
        } finally { vault.delete(id) }
    }

    @Test
    fun analyzerSendsChatAndResponsesWithUsageAndPersistsReports() {
        val arguments = InstrumentationRegistry.getArguments()
        val url = arguments.getString("fixtureUrl")
        assumeTrue("Requires local fixture endpoint", !url.isNullOrBlank())
        for (protocol in listOf("openai_chat_completions", "openai_responses")) {
            withEngine { engine ->
                val result = runModel(engine, url!!, "android-fixture", protocol, true, "fixture-key")
                assertTrue(result.text.contains("ARM64"))
                assertEquals(24L, result.usage.input)
                assertEquals(5L, result.usage.output)
                assertEquals(result.id, codec.decodeFromString<Report>(engine.loadReport(result.id)).id)
            }
        }
    }

    @Test
    fun confirmsAndAnalyzesFromTheComposeFlow() {
        val arguments = InstrumentationRegistry.getArguments()
        val url = arguments.getString("fixtureUrl")
        assumeTrue("Requires local fixture endpoint", !url.isNullOrBlank())
        val name = "界面联调-" + UUID.randomUUID().toString().take(6)
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        try {
            tap("设置")
            tap("模型与分析")
            tap("模型提供商", partial = true)
            tap("添加模型配置")
            fill("配置名称", name)
            fill("Base URL", url!!, partial = true)
            fill("Model ID", "android-fixture")
            fill("API Key", "fixture-key", partial = true)
            tap("支持图片输入")
            tap("启用流式输出")
            tap("允许本机或私有 IP 的明文 HTTP")
            tap("保存模型配置")
            await(name)
            tap("返回")
            tap("返回")
            tap("首页")
            tap("使用当前数据")
            await("新建分析")
            tap("图片")
            tap("预览消息")
            await("消息预览")
            tap("开始分析")
            await("提交给", partial = true)
            tap("确认发送")
            await("分析报告")
            compose.onNodeWithText("ARM64 APK 已打包", substring = true).performScrollTo().assertIsDisplayed()
        } finally {
            Engine(File(context.noBackupFilesDir, "chat_analyzer.sqlite3").absolutePath).use { engine ->
                codec.decodeFromString<List<Report>>(engine.history()).filter { it.profileName == name }
                    .forEach { engine.deleteReport(it.id) }
                codec.decodeFromString<List<Profile>>(engine.profiles()).filter { it.name == name }.forEach {
                    engine.deleteProfile(it.id)
                    Vault(context).delete(it.credentialId)
                }
            }
        }
    }

    private fun await(text: String, partial: Boolean = false) {
        compose.waitUntil(12_000) { compose.onAllNodesWithText(text, substring = partial).fetchSemanticsNodes().isNotEmpty() }
    }

    private fun tap(text: String, partial: Boolean = false) {
        val node = compose.onNodeWithText(text, substring = partial)
        if (text !in setOf("设置", "返回", "首页", "确认发送", "取消")) node.performScrollTo()
        node.performClick()
    }

    private fun fill(label: String, text: String, partial: Boolean = false) {
        compose.onNodeWithText(label, substring = partial).performScrollTo().performTextInput(text)
    }

    @Test
    fun generatesTextWithAnActualModel() {
        val arguments = InstrumentationRegistry.getArguments()
        val url = arguments.getString("liveUrl")
        val model = arguments.getString("liveModel")
        assumeTrue("Requires an external test model endpoint", !url.isNullOrBlank() && !model.isNullOrBlank())
        val protocols = if (arguments.getString("liveResponses") == "true") {
            listOf("openai_chat_completions", "openai_responses")
        } else listOf("openai_chat_completions")
        withEngine { engine ->
            for (protocol in protocols) {
                val result = runModel(engine, url!!, model!!, protocol, false, "")
                assertTrue(result.text.isNotBlank())
                assertTrue((result.usage.output ?: 0) > 0)
                assertEquals(1, result.requests)
            }
        }
    }

    private fun runModel(
        engine: Engine, url: String, name: String, protocol: String, vision: Boolean, key: String,
    ): Report {
        engine.loadMock().use { source ->
            source.prepare(codec.encodeToString(Query(includeImages = vision))).use { preview ->
                val profile = Profile(
                    id = "fixture", name = "Android test", protocol = protocol, baseUrl = url, model = name,
                    vision = vision, stream = true, contextWindow = 8192, timeoutSeconds = 25, allowLanHttp = true,
                )
                val options = Options("用中文写两句简要总结，并引用消息编号。", "", false, true, 2, false)
                preview.start(codec.encodeToString(profile), codec.encodeToString(Credential(key)), codec.encodeToString(options))
                    .use { run ->
                        repeat(300) {
                            run.result()?.let { return codec.decodeFromString(it) }
                            Thread.sleep(100)
                        }
                        error("分析超过 30 秒，状态 ${run.progress()}")
                    }
            }
        }
    }

    private fun withEngine(test: (Engine) -> Unit) {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val file = File.createTempFile("instrumentation-", ".sqlite3", context.cacheDir)
        try { Engine(file.absolutePath).use(test) }
        finally { file.delete() }
    }
}
