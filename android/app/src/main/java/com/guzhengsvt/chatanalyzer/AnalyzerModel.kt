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
import java.time.ZoneId
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal enum class Screen {
    Home, Filter, Preview, Running, Report, History, Agent, Templates, Settings, Providers,
    SettingsAnalysis, SettingsAppearance, SettingsData, SettingsUsage,
}

internal enum class DeleteData { OlderGroups, AllChats, AllReports }

internal class AnalyzerModel(private val app: Application) : AndroidViewModel(app) {
    private val vault = Vault(app)
    private var engine: Engine? = null
    private var source: SourceHandle? = null
    private var prepared: PreviewHandle? = null
    private var running: RunHandle? = null
    private var lastRequest: Pair<Profile, Options>? = null
    private var cancelOnStart = false
    private var task: kotlinx.coroutines.Job? = null
    var quickRun by mutableStateOf(false)
        private set
    var agentTurns by mutableStateOf<List<AgentTurn>>(emptyList())
        private set
    var agentActive by mutableStateOf(false)
        private set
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
    var autoSync by mutableStateOf(false)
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
            autoSync = onIo { store.getSetting("auto_import_native") == "true" }
            updateLibrary()
            if (autoSync) syncNativeSources(inform = false)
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

    private suspend fun updateLibrary(openFilter: Boolean = false, keepQuery: Boolean = false) {
        val (handle, catalog) = onIo {
            val current = store.chatLibrary()
            try {
                val data = codec.decodeFromString<SourceIndex>(current.index(if (keepQuery) codec.encodeToString(query.scopes) else "[]"))
                current to data
            } catch (failure: Exception) { current.destroy(); throw failure }
        }
        source?.destroy()
        prepared?.destroy()
        val available = catalog.status.messageCount > 0
        source = if (available) handle else null
        if (!available) handle.destroy()
        prepared = null
        liveReportId = null
        lastRequest = null
        preview = null
        priorReport = null
        mergePrevious = false
        rows = emptyList()
        index = catalog.takeIf { available }
        members = catalog.members
        if (!keepQuery || !available) query = Query()
        retryAvailable = false
        if (openFilter && available) screen = Screen.Filter
    }

    fun syncNative() = work { syncNativeSources(inform = true) }

    private suspend fun syncNativeSources(inform: Boolean) {
        importing = true
        val files = NativeChatFiles(app)
        var count = 0uL
        var successes = 0
        val failures = mutableSetOf<String>()
        NativeImportTask().use { control ->
            nativeTask = control
            try {
                val candidates = onIo { files.list() }
                if (candidates.isEmpty()) {
                    message = "没有找到可读取的 QQ 或微信原库。"
                    return
                }
                for (file in candidates) {
                    currentCoroutineContext().ensureActive()
                    try {
                        count += onIo {
                            val root = File(app.cacheDir, "imports")
                            val directory = Files.createTempDirectory(root.toPath(), "native-").toFile()
                            try {
                                val copy = File(directory, "source.db")
                                files.copySnapshot(file, copy)
                                currentCoroutineContext().ensureActive()
                                store.syncNative(copy.absolutePath, file.platform, file.identity, control)
                            } finally { directory.deleteRecursively() }
                        }
                        successes++
                    } catch (failure: CancellationException) { throw failure }
                    catch (failure: Exception) { failures += "${platformLabel(file.platform)}：${failure.message ?: "无法读取"}" }
                }
                if (failures.isNotEmpty()) message = "新增 $count 条。\n${failures.joinToString("\n")}"
                else if (inform || count > 0uL) message = if (count == 0uL) "没有新增消息。" else "已导入 $count 条新消息。"
            } finally {
                nativeTask = null
                if (successes > 0 || control.isCancelled()) {
                    withContext(NonCancellable) { updateLibrary() }
                }
            }
        }
    }

    fun importConversation(uri: Uri) = work {
        importing = true
        NativeImportTask().use { control ->
            nativeTask = control
            try {
                val count = onIo {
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
                        store.saveChatFile(cache.absolutePath, control)
                    } finally { cache.delete() }
                }
                updateLibrary(openFilter = true)
                if (count == 0uL) message = "没有新增消息。"
            } finally {
                nativeTask = null
                if (control.isCancelled()) withContext(NonCancellable) { updateLibrary() }
            }
        }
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
        members = emptyList()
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
        quickRun = false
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

    fun setChatPreferences(chat: Conversation, pinned: Boolean = chat.pinned, favorite: Boolean = chat.favorite) = work {
        onIo { store.setChatPreferences(codec.encodeToString(chat.scope), pinned, favorite) }
        updateLibrary(keepQuery = true)
    }

    fun summarizeFavorite(chat: Conversation) = work {
        val profile = profiles.firstOrNull { it.id == selectedProfileId } ?: error("请先添加和选择模型")
        cancelOnStart = false
        quickRun = true
        retryAvailable = false
        progress = Progress("pending")
        screen = Screen.Running
        try {
            val job = onIo {
                store.quickSummary(
                    codec.encodeToString(chat.scope),
                    codec.encodeToString(networkProfile(profile)),
                    codec.encodeToString(vault.read(profile.credentialId)),
                )
            }
            report = codec.decodeFromString<Report>(awaitResult(job, updateProgress = true))
            liveReportId = null
            refresh()
            screen = Screen.Report
        } catch (failure: CancellationException) {
            throw failure
        } catch (failure: Exception) {
            progress = Progress(if (cancelOnStart) "cancelled" else "failed", error = failure.message)
        }
    }

    fun askAgent(question: String) = work {
        val profile = profiles.firstOrNull { it.id == selectedProfileId } ?: error("请先添加和选择模型")
        val previous = agentTurns.lastOrNull { it.reply?.query != null }
        val previousQuestion = agentTurns.lastOrNull { it.reply != null }?.question
        val input = AgentInput(question, ZoneId.systemDefault().id, previous?.reply?.query, previousQuestion, previous?.reply?.text)
        cancelOnStart = false
        agentActive = true
        agentTurns = agentTurns + AgentTurn(question)
        try {
            val job = onIo {
                store.askAgent(
                    codec.encodeToString(input),
                    codec.encodeToString(networkProfile(profile)),
                    codec.encodeToString(vault.read(profile.credentialId)),
                )
            }
            val reply = codec.decodeFromString<AgentReply>(awaitResult(job, updateProgress = false))
            agentTurns = agentTurns.dropLast(1) + AgentTurn(question, reply)
            refresh()
        } catch (failure: CancellationException) {
            throw failure
        } catch (failure: Exception) {
            agentTurns = agentTurns.dropLast(1) + AgentTurn(
                question, error = if (cancelOnStart) "已取消查询" else failure.message ?: "查询失败",
            )
        } finally {
            agentActive = false
        }
    }

    fun clearAgent() {
        if (!agentActive) agentTurns = emptyList()
    }

    private suspend fun awaitResult(job: RunHandle, updateProgress: Boolean): String {
        running = job
        if (cancelOnStart) job.cancel()
        try {
            while (true) {
                if (updateProgress) progress = onIo { codec.decodeFromString(job.progress()) }
                val result = onIo { job.result() }
                if (result != null) return result
                delay(180)
            }
        } finally {
            running = null
            job.destroy()
        }
    }

    fun cancel() { cancelOnStart = true; running?.cancel() }

    fun report(id: String) = work {
        report = onIo { codec.decodeFromString(store.loadReport(id)) }
        quickRun = false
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
            "auto_import_native" -> autoSync = value == "true"
        }
    }

    fun clearRetries() = work {
        onIo { store.clearRetries() }
        retryAvailable = false
        message = "已清理未完成的中间摘要"
    }

    fun deleteData(selection: DeleteData) = work {
        when (selection) {
            DeleteData.AllReports -> {
                val count = onIo { store.clearReports() }
                report = null
                liveReportId = null
                priorReport = null
                lastRequest = null
                refresh()
                message = "已删除 $count 份分析报告。"
            }
            DeleteData.OlderGroups, DeleteData.AllChats -> {
                val days = if (selection == DeleteData.OlderGroups) 7u else null
                val count = onIo { store.deleteChats(days) }
                updateLibrary()
                message = "已删除 $count 条导入消息。"
            }
        }
        clearAgent()
    }

    fun saveAlias(scope: Scope, sender: String?, name: String) = work {
        onIo { store.renameChat(codec.encodeToString(scope), sender, name) }
        updateLibrary(keepQuery = true)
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
