package com.guzhengsvt.chatanalyzer

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.guzhengsvt.chatanalyzer.rust.Engine
import java.io.File
import java.util.UUID
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class AnalyzerAndroidTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun opensMockPreviewAndDisplaysImage() {
        compose.onNodeWithText("加载模拟数据").assertIsDisplayed()
        compose.waitUntil(10_000) { compose.onAllNodesWithText("加载模拟数据").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("加载模拟数据").performClick()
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
            tap("首页")
            tap("加载模拟数据")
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
        if (text !in setOf("设置", "返回", "首页", "确认发送")) node.performScrollTo()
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
