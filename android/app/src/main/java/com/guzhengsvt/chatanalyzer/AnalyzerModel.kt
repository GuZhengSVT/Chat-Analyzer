package com.guzhengsvt.chatanalyzer

import android.app.Application
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.ConnectivityManager
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.guzhengsvt.chatanalyzer.rust.Engine
import com.guzhengsvt.chatanalyzer.rust.NativeImportTask
import com.guzhengsvt.chatanalyzer.rust.PreviewHandle
import com.guzhengsvt.chatanalyzer.rust.RunHandle
import com.guzhengsvt.chatanalyzer.rust.SourceHandle
import java.io.File
import java.nio.file.Files
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal enum class Screen { Home, Filter, Preview, Running, Report, History, Templates, Settings, Providers }

internal class AnalyzerModel(private val app: Application) : AndroidViewModel(app) {
    private val vault = Vault(app)
    private var engine: Engine? = null
    private var source: SourceHandle? = null
    private var prepared: PreviewHandle? = null
    private var running: RunHandle? = null
    private var lastRequest: Pair<Profile, Options>? = null
    private var cancelOnStart = false
    private var task: kotlinx.coroutines.Job? = null
    private var nativeTask: NativeImportTask? = null

    var screen by mutableStateOf(Screen.Home)
    var providerReturn by mutableStateOf(Screen.Settings)
        private set
    var reusePrevious by mutableStateOf(false)
    var busy by mutableStateOf(false)
        private set
    var importing by mutableStateOf(false)
        private set
    var nativeChoices by mutableStateOf<List<NativeChatFile>?>(null)
    var message by mutableStateOf<String?>(null)
    var index by mutableStateOf<SourceIndex?>(null)
        private set
    var members by mutableStateOf<List<Member>>(emptyList())
        private set
    var query by mutableStateOf(Query())
    var profiles by mutableStateOf<List<Profile>>(emptyList())
        private set
    var templates by mutableStateOf<List<Template>>(emptyList())
        private set
    var history by mutableStateOf<List<Report>>(emptyList())
        private set
    var priorReport by mutableStateOf<Report?>(null)
        private set
    var mergePrevious by mutableStateOf(false)
    var preview by mutableStateOf<Preview?>(null)
        private set
    var rows by mutableStateOf<List<Row>>(emptyList())
        private set
    var page by mutableStateOf(0)
        private set
    var progress by mutableStateOf<Progress?>(null)
        private set
    var report by mutableStateOf<Report?>(null)
        private set
    var liveReportId by mutableStateOf<String?>(null)
        private set
    var selectedProfileId by mutableStateOf("")
    var selectedTemplateId by mutableStateOf("general")
    var instruction by mutableStateOf("")
    var skipImages by mutableStateOf(false)
    var snapshot by mutableStateOf(false)
    var concurrency by mutableStateOf(2)
    var retryAvailable by mutableStateOf(false)
        private set
    var testMessage by mutableStateOf<String?>(null)
    var remoteModels by mutableStateOf<List<String>>(emptyList())
        private set
    var theme by mutableStateOf("system")
        private set

    init {
        work {
            engine = onIo {
                val imports = File(app.cacheDir, "imports").apply { mkdirs() }
                imports.listFiles()?.forEach { it.deleteRecursively() }
                Engine(File(app.noBackupFilesDir, "chat_analyzer.sqlite3").absolutePath)
            }
            refresh()
            onIo { vault.retain(profiles.map { it.credentialId }.toSet()) }
            theme = onIo { store.getSetting("theme") } ?: "system"
            concurrency = onIo { store.getSetting("concurrency")?.toIntOrNull() } ?: 2
        }
    }

    private val store get() = checkNotNull(engine) { "应用本地存储正在初始化" }

    private suspend fun <T> onIo(block: suspend () -> T): T = withContext(Dispatchers.IO) { block() }

    private fun work(block: suspend () -> Unit) {
        if (busy) return
        busy = true
        task = viewModelScope.launch {
            try { block() }
            catch (error: CancellationException) { throw error }
            catch (_: kotlinx.serialization.SerializationException) { message = "配置 JSON 格式无效" }
            catch (error: Exception) { message = error.message ?: "操作失败" }
            finally { busy = false; importing = false }
        }
    }

    private suspend fun refresh() {
        val records = onIo {
            Triple(
                codec.decodeFromString<List<Profile>>(store.profiles()),
                codec.decodeFromString<List<Template>>(store.templates()),
                codec.decodeFromString<List<Report>>(store.history())
            )
        }
        profiles = records.first
        templates = records.second
        history = records.third
        if (profiles.none { it.id == selectedProfileId }) selectedProfileId = profiles.firstOrNull()?.id.orEmpty()
        if (templates.none { it.id == selectedTemplateId }) selectedTemplateId = "general"
    }

    fun navigate(destination: Screen) {
        if (screen == Screen.Running && (running != null || busy)) return
        screen = destination
    }

    fun openProviders(returnTo: Screen) {
        providerReturn = returnTo
        navigate(Screen.Providers)
    }

    private suspend fun installSource(handle: SourceHandle) {
        val catalog = try { onIo { codec.decodeFromString<SourceIndex>(handle.index("[]")) } }
        catch (error: Exception) { handle.destroy(); throw error }
        source?.destroy()
        prepared?.destroy()
        source = handle
        prepared = null
        liveReportId = null
        preview = null
        priorReport = null
        mergePrevious = false
        rows = emptyList()
        index = catalog
        members = catalog.members
        query = Query()
        retryAvailable = false
        lastRequest = null
        screen = Screen.Filter
    }

    fun mock() = work { installSource(onIo { store.loadMock() }) }

    fun findNative() = work {
        val candidates = onIo { NativeChatFiles(app).list() }
        if (candidates.isEmpty()) message = "没有找到具备离线解析条件的 QQ 或微信原库。"
        else nativeChoices = candidates
    }

    fun importNative(file: NativeChatFile) = work {
        nativeChoices = null
        importing = true
        NativeImportTask().use { control ->
            nativeTask = control
            try {
                val imported = onIo {
                    val root = File(app.cacheDir, "imports")
                    val directory = Files.createTempDirectory(root.toPath(), "native-").toFile()
                    try {
                        val copy = File(directory, "source.db")
                        NativeChatFiles(app).copySnapshot(file, copy)
                        currentCoroutineContext().ensureActive()
                        val handle = store.importNative(copy.absolutePath, file.platform, file.identity, control)
                        try {
                            currentCoroutineContext().ensureActive()
                            handle
                        } catch (error: CancellationException) { handle.destroy(); throw error }
                    } finally { directory.deleteRecursively() }
                }
                installSource(imported)
            } finally { nativeTask = null }
        }
    }

    fun importConversation(uri: Uri) = work {
        importing = true
        val imported = onIo {
            val cache = File.createTempFile("source-", ".import", File(app.cacheDir, "imports"))
            try {
                val input = app.contentResolver.openInputStream(uri) ?: error("无法打开选定文件")
                input.use { stream ->
                    cache.outputStream().use { output ->
                        val buffer = ByteArray(64 * 1024)
                        var size = 0L
                        while (true) {
                            currentCoroutineContext().ensureActive()
                            val read = stream.read(buffer)
                            if (read == -1) break
                            size += read
                            check(size <= 48L * 1024 * 1024) { "导入文件超过 48 MiB" }
                            output.write(buffer, 0, read)
                        }
                    }
                }
                currentCoroutineContext().ensureActive()
                store.importFile(cache.absolutePath)
            } finally { cache.delete() }
        }
        installSource(imported)
    }

    fun cancelImport() {
        if (importing) {
            nativeTask?.cancel()
            task?.cancel()
            message = "已取消导入"
        }
    }

    fun updateScope(next: Query) {
        query = next
        val handle = source ?: return
        viewModelScope.launch {
            try {
                val catalog = index ?: return@launch
                val matching = next.scopes.ifEmpty {
                    catalog.conversations.filter { conversation ->
                        (next.platforms.isEmpty() || conversation.platform in next.platforms) &&
                            (next.accountId == null || (conversation.accountId == next.accountId && conversation.platform == next.accountPlatform)) &&
                            (next.kinds.isEmpty() || conversation.kind in next.kinds)
                    }.map(Conversation::scope)
                }
                val result = if (matching.isEmpty()) emptyList() else onIo {
                    codec.decodeFromString<SourceIndex>(handle.index(codec.encodeToString(matching))).members
                }
                if (query.platforms == next.platforms && query.accountId == next.accountId &&
                    query.accountPlatform == next.accountPlatform && query.kinds == next.kinds && query.scopes == next.scopes) members = result
            } catch (_: IllegalStateException) {
                if (source === handle) message = "此数据源已关闭"
            } catch (error: Exception) {
                if (source === handle) message = error.message ?: "无法读取成员"
            }
        }
    }

    fun prepare(next: Query) = work {
        val handle = source ?: error("请先选择数据源")
        val current = onIo { handle.prepare(codec.encodeToString(next)) }
        val data = try {
            onIo { Triple(codec.decodeFromString<Preview>(current.info()), codec.decodeFromString<List<Row>>(current.page(0u)), current.previousReportId()) }
        } catch (error: Exception) { current.destroy(); throw error }
        prepared?.destroy()
        prepared = current
        liveReportId = null
        preview = data.first
        rows = data.second
        priorReport = history.firstOrNull { it.id == data.third }
        mergePrevious = false
        val scope = defaultScope()
        if (scope != null) {
            val value = onIo { store.getSetting(defaultKey(scope)) }
            if (value != null) {
                val defaults = codec.decodeFromString<ConversationDefaults>(value)
                if (profiles.any { it.id == defaults.modelId }) selectedProfileId = defaults.modelId
                if (templates.any { it.id == defaults.templateId }) selectedTemplateId = defaults.templateId
            }
        }
        page = 0
        skipImages = false
        retryAvailable = false
        reusePrevious = false
        lastRequest = null
        screen = Screen.Preview
    }

    fun defaultScope(): Scope? {
        val only = query.scopes.singleOrNull() ?: return null
        return only.takeIf { index?.conversations?.any { conversation -> conversation.scope == only && conversation.kind == "group" } == true }
    }

    fun saveConversationDefaults() = work {
        val scope = defaultScope() ?: error("请选择一个群聊")
        check(selectedProfileId.isNotEmpty()) { "请先选择模型" }
        val defaults = ConversationDefaults(selectedProfileId, selectedTemplateId)
        onIo { store.saveSetting(defaultKey(scope), codec.encodeToString(defaults)) }
        message = "已保存此群聊的默认模型和模板"
    }

    private fun defaultKey(scope: Scope) = "conversation-defaults:" + codec.encodeToString(scope)

    fun lookupRow(reference: String, found: (Row) -> Unit) = work {
        val handle = prepared ?: error("预览已关闭")
        val index = reference.removePrefix("M").toIntOrNull()?.minus(1) ?: error("消息编号无效")
        require(index >= 0) { "消息编号无效" }
        val offset = index / PAGE_SIZE * PAGE_SIZE
        val row = onIo { codec.decodeFromString<List<Row>>(handle.page(offset.toUInt())) }
            .getOrNull(index % PAGE_SIZE) ?: error("找不到该消息")
        found(row)
    }

    fun loadPage(next: Int) = work {
        val handle = prepared ?: return@work
        rows = onIo { codec.decodeFromString(handle.page((next * PAGE_SIZE).toUInt())) }
        page = next
    }

    suspend fun image(row: Int, image: Int): Bitmap {
        val handle = prepared ?: error("预览已关闭")
        return onIo {
            val bytes = handle.image(row.toUInt(), image.toUInt())
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: error("无法显示图片")
        }
    }

    fun start(retry: Boolean = false, followUp: String? = null, fromPreview: Boolean = false) = work {
        val handle = prepared ?: error("请重新生成预览")
        val request = when {
            retry -> lastRequest ?: error("找不到可继续的任务")
            followUp != null -> {
                val (profile, lastOptions) = lastRequest ?: error("找不到该报告的模型配置")
                check(profiles.any { it.id == profile.id && it == profile }) { "模型配置已更改，请从消息预览重新分析" }
                val previous = report?.text ?: error("请先打开分析报告")
                profile to lastOptions.copy(instruction = "请回答后续问题：\n$followUp", previousReport = previous)
            }
            fromPreview -> {
                val profile = profiles.firstOrNull { it.id == selectedProfileId } ?: error("请先添加和选择模型")
                val template = templates.firstOrNull { it.id == selectedTemplateId } ?: error("请选择提示词模板")
                val previous = priorReport?.takeIf { mergePrevious }?.text
                val request = if (previous == null) instruction else
                    "请将旧报告与本次新增消息整合为一份报告，标明新增内容。\n$instruction"
                profile to Options(template.body, request, skipImages, snapshot, concurrency, false, previous)
            }
            else -> error("请从消息预览启动分析")
        }
        val (selected, options) = request
        lastRequest = request
        val extra = options.copy(retry = retry || (fromPreview && reusePrevious))
        cancelOnStart = false
        progress = Progress("pending")
        screen = Screen.Running
        val job = try {
            onIo {
                handle.start(codec.encodeToString(networkProfile(selected)), codec.encodeToString(vault.read(selected.credentialId)), codec.encodeToString(extra))
            }
        } catch (error: Exception) {
            progress = Progress("failed", error = error.message)
            retryAvailable = true
            throw error
        }
        running = job
        if (cancelOnStart) job.cancel()
        try {
            while (true) {
                progress = onIo { codec.decodeFromString(job.progress()) }
                val result = onIo { job.result()?.let { codec.decodeFromString<Report>(it) } }
                if (result != null) {
                    report = result
                    liveReportId = result.id
                    retryAvailable = false
                    refresh()
                    screen = Screen.Report
                    break
                }
                delay(180)
            }
        } catch (error: CancellationException) {
            job.cancel()
            throw error
        } catch (error: Exception) {
            retryAvailable = true
            progress = onIo { codec.decodeFromString(job.progress()) }
            if (progress?.error == null) progress = Progress("failed", error = error.message)
        } finally {
            running = null
            job.destroy()
        }
    }

    fun cancel() { cancelOnStart = true; running?.cancel() }

    fun report(id: String) = work {
        report = onIo { codec.decodeFromString(store.loadReport(id)) }
        screen = Screen.Report
    }

    fun deleteReport(id: String) = work {
        onIo { store.deleteReport(id) }
        refresh()
        if (report?.id == id) report = null
    }

    fun saveProfile(profile: Profile, credential: Credential?, onSaved: () -> Unit) = work {
        val id = profile.id.ifEmpty { UUID.randomUUID().toString() }
        val previous = profiles.firstOrNull { it.id == id }
        val nextReference = if (credential != null) UUID.randomUUID().toString() else previous?.credentialRef
        val value = profile.copy(id = id, credentialRef = nextReference)
        requireCredentialDecision(value, credential)
        onIo {
            if (credential != null) vault.write(value.credentialId, credential)
            try { store.saveProfile(codec.encodeToString(value)) }
            catch (error: Exception) {
                if (credential != null) vault.delete(value.credentialId)
                throw error
            }
            if (credential != null && previous != null) vault.delete(previous.credentialId)
        }
        selectedProfileId = id
        refresh()
        onSaved()
    }

    fun deleteProfile(id: String) = work {
        val profile = profiles.firstOrNull { it.id == id } ?: return@work
        onIo { store.deleteProfile(id); vault.delete(profile.credentialId) }
        refresh()
    }

    fun resetConnection() { testMessage = null; remoteModels = emptyList() }

    fun connection(profile: Profile, credential: Credential?, vision: Boolean, list: Boolean = false) = work {
        testMessage = null
        remoteModels = emptyList()
        try {
            requireCredentialDecision(profile, credential)
            val value = networkProfile(profile)
            val result = onIo {
                val auth = credential ?: if (profile.id.isNotEmpty()) vault.read(profile.credentialId) else Credential()
                val credentials = codec.encodeToString(auth)
                if (list) store.remoteModels(codec.encodeToString(value), credentials)
                else store.testProvider(codec.encodeToString(value), credentials, vision)
            }
            if (list) {
                remoteModels = codec.decodeFromString(result)
                testMessage = "找到 ${remoteModels.size} 个模型"
            } else {
                testMessage = codec.decodeFromString<Completion>(result).text
            }
        } catch (error: Exception) {
            testMessage = error.message ?: "连接测试失败"
        }
    }

    private fun requireCredentialDecision(profile: Profile, credential: Credential?) {
        val stored = profiles.firstOrNull { it.id == profile.id }
        check(stored == null || stored.baseUrl == profile.baseUrl || credential != null) {
            "更改 API 地址时请选择替换或清空已保存凭证"
        }
    }

    private fun networkProfile(profile: Profile): Profile {
        if (profile.proxy != null || profile.allowLanHttp) return profile
        val manager = app.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val systemProxy = manager.defaultProxy ?: return profile
        if (systemProxy.host.isNullOrBlank() || systemProxy.port !in 1..65535) return profile
        val host = systemProxy.host.orEmpty()
        val formatted = if (host.contains(':')) "[$host]" else host
        return profile.copy(proxy = "http://$formatted:${systemProxy.port}")
    }

    fun saveTemplate(template: Template, onSaved: () -> Unit = {}) = work {
        onIo { store.saveTemplate(codec.encodeToString(template.copy(id = template.id.ifEmpty { UUID.randomUUID().toString() }))) }
        refresh()
        onSaved()
    }

    fun restoreTemplate(id: String) = work {
        onIo { store.restoreTemplate(id) }
        refresh()
    }

    fun setting(id: String, value: String) = work {
        onIo { store.saveSetting(id, value) }
        when (id) {
            "theme" -> theme = value
            "concurrency" -> concurrency = value.toInt()
        }
    }

    fun clearRetries() = work {
        onIo { store.clearRetries() }
        retryAvailable = false
        message = "已清理未完成的中间摘要"
    }

    fun clearSource() {
        if (busy) return
        source?.destroy()
        prepared?.destroy()
        source = null
        prepared = null
        preview = null
        priorReport = null
        mergePrevious = false
        liveReportId = null
        index = null
        rows = emptyList()
        members = emptyList()
    }

    fun export(uri: Uri, data: String) = work {
        onIo {
            val output = app.contentResolver.openOutputStream(uri, "wt") ?: error("无法打开导出位置")
            output.bufferedWriter(Charsets.UTF_8).use { it.write(data) }
        }
        message = "已导出"
    }

    fun readConfig(uri: Uri, read: (String) -> Unit) = work {
        val text = onIo {
            val input = app.contentResolver.openInputStream(uri) ?: error("无法读取配置")
            input.use {
                val output = java.io.ByteArrayOutputStream()
                val buffer = ByteArray(8192)
                while (true) {
                    val count = it.read(buffer)
                    if (count < 0) break
                    check(output.size() + count <= 262_144) { "配置文件超过 256 KiB" }
                    output.write(buffer, 0, count)
                }
                output.toByteArray().decodeToString()
            }
        }
        read(text)
    }

    override fun onCleared() {
        nativeTask?.cancel()
        running?.cancel()
        source?.destroy()
        prepared?.destroy()
        engine?.destroy()
    }

    companion object { const val PAGE_SIZE = 40 }
}
