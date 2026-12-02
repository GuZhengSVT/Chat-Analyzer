package com.guzhengsvt.chatanalyzer

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.foundation.Image
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.ResolverStyle
import java.util.Locale

class MainActivity : ComponentActivity() {
    private val model by viewModels<AnalyzerModel>()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            val dark = when (model.theme) {
                "dark" -> true
                "light" -> false
                else -> isSystemInDarkTheme()
            }
            val scheme = if (Build.VERSION.SDK_INT >= 31 && model.theme == "system") {
                if (dark) dynamicDarkColorScheme(this) else dynamicLightColorScheme(this)
            } else {
                if (dark) darkColorScheme(primary = Color(0xFF80D5C4), secondary = Color(0xFFAFCCC5))
                else lightColorScheme(primary = Color(0xFF006B5E), secondary = Color(0xFF49635D), surface = Color(0xFFFFFBFF))
            }
            SideEffect { WindowCompat.getInsetsController(window, window.decorView).isAppearanceLightStatusBars = !dark }
            MaterialTheme(colorScheme = scheme) { AnalyzerApp(model) }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AnalyzerApp(model: AnalyzerModel) {
    val context = LocalContext.current
    val import = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        if (result.resultCode == Activity.RESULT_OK) {
            val uri = result.data?.data ?: result.data?.clipData?.getItemAt(0)?.uri
            if (uri?.scheme == ContentResolver.SCHEME_CONTENT) model.importConversation(uri)
            else model.message = "文件选择器没有授予读取权限，请从可分享的文件位置重新选择。"
        }
    }
    fun chooseChatFile() {
        for (intent in chatFilePickerIntents(context.packageManager)) {
            try {
                import.launch(intent)
                return
            } catch (_: ActivityNotFoundException) {
                continue
            } catch (_: SecurityException) {
                continue
            }
        }
        model.message = "无法打开文件选择器。"
    }
    fun back() {
        model.navigate(when (model.screen) {
            Screen.Filter, Screen.History, Screen.Agent, Screen.Settings -> Screen.Home
            Screen.Templates, Screen.SettingsAnalysis, Screen.SettingsAppearance, Screen.SettingsData, Screen.SettingsUsage -> Screen.Settings
            Screen.Preview -> Screen.Filter
            Screen.Running -> if (model.quickRun) Screen.Home else Screen.Preview
            Screen.Report -> when {
                model.quickRun -> Screen.Home
                model.report?.id == model.liveReportId -> Screen.Preview
                else -> Screen.History
            }
            Screen.Providers -> model.providerReturn
            Screen.Home -> Screen.Home
        })
    }
    BackHandler(model.screen != Screen.Home) { back() }
    val agent = model.screen == Screen.Agent
    val agentKeyboard = agent && WindowInsets.ime.getBottom(LocalDensity.current) > 0
    Scaffold(
        modifier = if (agent) Modifier.imePadding() else Modifier,
        topBar = {
            TopAppBar(
                title = { Text(when (model.screen) {
                    Screen.Home -> "Chat Analyzer"
                    Screen.Filter -> "新建分析"
                    Screen.Preview -> "消息预览"
                    Screen.Running -> "分析进度"
                    Screen.Report -> "分析报告"
                    Screen.History -> "历史记录"
                    Screen.Agent -> "Agent"
                    Screen.Templates -> "提示词模板"
                    Screen.Settings -> "设置"
                    Screen.SettingsAnalysis -> "模型与分析"
                    Screen.SettingsAppearance -> "外观"
                    Screen.SettingsData -> "导入与数据"
                    Screen.SettingsUsage -> "模型用量"
                    Screen.Providers -> "模型提供商"
                }) },
                navigationIcon = {
                    if (model.screen in setOf(Screen.Filter, Screen.Preview, Screen.Running, Screen.Report, Screen.Providers, Screen.Templates, Screen.SettingsAnalysis, Screen.SettingsAppearance, Screen.SettingsData, Screen.SettingsUsage)) {
                        TextButton(onClick = ::back, enabled = !model.busy) { Text("返回") }
                    }
                },
            )
        },
        bottomBar = {
            if (!agentKeyboard && model.screen in setOf(Screen.Home, Screen.History, Screen.Agent, Screen.Settings)) {
                Surface(color = MaterialTheme.colorScheme.surfaceContainer, tonalElevation = 3.dp) {
                    Row(
                        Modifier.fillMaxWidth().windowInsetsPadding(WindowInsets.navigationBars).padding(horizontal = 8.dp, vertical = 8.dp),
                        horizontalArrangement = Arrangement.SpaceEvenly,
                    ) {
                        for ((target, label) in listOf(Screen.Home to "首页", Screen.Agent to "Agent", Screen.History to "历史", Screen.Settings to "设置")) {
                            if (model.screen == target) FilledTonalButton(onClick = { model.navigate(target) }, modifier = Modifier.weight(1f)) { Text(label) }
                            else TextButton(onClick = { model.navigate(target) }, modifier = Modifier.weight(1f)) { Text(label) }
                        }
                    }
                }
            }
        },
    ) { insets ->
        Column(Modifier.fillMaxSize().padding(insets)) {
            if (model.busy && model.screen != Screen.Running && !model.agentActive) LinearProgressIndicator(Modifier.fillMaxWidth())
            if (model.importing) TextButton(onClick = model::cancelImport) { Text("取消导入") }
            key(model.screen) {
                when (model.screen) {
                    Screen.Home -> Home(model, ::chooseChatFile)
                    Screen.Filter -> Filter(model)
                    Screen.Preview -> PreviewScreen(model)
                    Screen.Running -> Running(model)
                    Screen.Report -> ResultScreen(model)
                    Screen.History -> History(model)
                    Screen.Agent -> AgentScreen(model)
                    Screen.Templates -> TemplatesScreen(model)
                    Screen.Settings -> SettingsScreen(model)
                    Screen.SettingsAnalysis -> AnalysisSettings(model)
                    Screen.SettingsAppearance -> AppearanceSettings(model)
                    Screen.SettingsData -> DataSettings(model)
                    Screen.SettingsUsage -> UsageSettings(model)
                    Screen.Providers -> ProvidersScreen(model)
                }
            }
        }
    }
    model.message?.let { message ->
        AlertDialog(
            onDismissRequest = { model.message = null },
            title = { Text("Chat Analyzer") },
            text = { Text(message) },
            confirmButton = { TextButton(onClick = { model.message = null }) { Text("确定") } },
        )
    }
}

@Composable
internal fun Page(content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).imePadding(),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Spacer(Modifier.height(2.dp))
        content()
        Spacer(Modifier.height(20.dp))
    }
}

@Composable
internal fun Section(title: String) {
    Text(title, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.primary)
}

@Composable
internal fun Field(value: String, update: (String) -> Unit, label: String, numeric: Boolean = false, lines: Int = 1) {
    OutlinedTextField(
        value, update, Modifier.fillMaxWidth(), label = { Text(label) },
        singleLine = lines == 1, minLines = lines, maxLines = if (lines == 1) 1 else 10,
        keyboardOptions = if (numeric) KeyboardOptions(keyboardType = KeyboardType.Number) else KeyboardOptions.Default,
    )
}

@Composable
internal fun Toggle(label: String, checked: Boolean, enabled: Boolean = true, set: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).toggleable(checked, enabled = enabled, role = Role.Checkbox, onValueChange = set),
        horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
    ) {
        Checkbox(checked, onCheckedChange = null, enabled = enabled)
        Text(label)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun Choices(content: @Composable FlowRowScope.() -> Unit) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), content = content)
}

@Composable
internal fun Choice(label: String, selected: Boolean, onClick: () -> Unit) {
    FilterChip(selected, onClick, { Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis) })
}

private fun <T> List<T>.toggle(item: T) = if (item in this) this - item else this + item

private data class AliasTarget(val scope: Scope, val sender: String?, val current: String)

@Composable
private fun Home(model: AnalyzerModel, onImport: () -> Unit) {
    var showFavorites by remember { mutableStateOf(false) }
    Page {
        val source = model.index?.status
        ElevatedCard(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("开始聊天分析", style = MaterialTheme.typography.headlineSmall)
                Text(source?.let { "${it.label} · ${it.messageCount} 条消息" } ?: "同步本机聊天记录或导入聊天文件。")
                val action = Modifier.fillMaxWidth()
                OutlinedButton(onClick = model::syncNative, enabled = !model.busy, modifier = action) { Text("读取本机 QQ / 微信原库") }
                OutlinedButton(onClick = onImport, enabled = !model.busy, modifier = action) { Text("导入聊天文件") }
                OutlinedButton(onClick = { model.navigate(Screen.Filter) }, enabled = source != null && !model.busy, modifier = action) {
                    Text("使用当前数据")
                }
            }
        }
        if (source != null) {
            val favorites = model.index?.conversations.orEmpty().filter { it.favorite }
                .sortedByDescending { it.latestMs }
            if (favorites.isNotEmpty()) {
                Section("收藏群聊")
                val profile = model.profiles.firstOrNull { it.id == model.selectedProfileId }
                if (profile != null) Text("最近 24 小时 · 最多 500 条文本 · 发送至 ${profile.name}",
                    style = MaterialTheme.typography.bodySmall)
                else TextButton(onClick = { model.openProviders(Screen.Home) }) { Text("添加模型以总结收藏群聊") }
                (if (showFavorites) favorites else favorites.take(3)).forEach { chat ->
                    OutlinedCard(Modifier.fillMaxWidth()) {
                        Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp),
                            verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(chat.name, maxLines = 2, overflow = TextOverflow.Ellipsis)
                                Text(platformLabel(chat.platform), style = MaterialTheme.typography.labelMedium)
                            }
                            TextButton(onClick = { model.summarizeFavorite(chat) },
                                enabled = profile != null && !model.busy) { Text("总结") }
                        }
                    }
                }
                if (favorites.size > 3) TextButton(onClick = { showFavorites = !showFavorites }) {
                    Text(if (showFavorites) "收起收藏" else "查看全部 ${favorites.size} 个收藏")
                }
            }
            Section("快捷分析")
            Choices {
                Choice("今日群聊", false) {
                    model.updateScope(model.query.copy(kinds = listOf("group"), scopes = emptyList(), senders = emptyList(),
                        startTimeMs = System.currentTimeMillis() - 86_400_000, endTimeMs = null))
                    model.navigate(Screen.Filter)
                }
                Choice("上次分析之后", false) {
                    model.query = model.query.copy(sinceLast = true)
                    model.navigate(Screen.Filter)
                }
                Choice("技术讨论", false) {
                    model.selectedTemplateId = "technical"
                    model.navigate(Screen.Filter)
                }
                Choice("重要信息", false) {
                    model.selectedTemplateId = "important"
                    model.navigate(Screen.Filter)
                }
            }
        }
        if (model.history.isNotEmpty()) {
            Section("最近分析")
            model.history.take(3).forEach { report -> ReportCard(report) { model.report(report.id) } }
        }
    }
}

@Composable
private fun Filter(model: AnalyzerModel) {
    val source = model.index ?: return
    val current = model.query
    val accounts = source.accounts.filter { current.platforms.isEmpty() || it.platform in current.platforms }
    val available = source.conversations.filter { conversation ->
        (current.platforms.isEmpty() || conversation.platform in current.platforms) &&
            (current.accountId == null || (conversation.accountId == current.accountId && conversation.platform == current.accountPlatform)) &&
            (current.kinds.isEmpty() || conversation.kind in current.kinds)
    }
    var conversationSearch by remember { mutableStateOf("") }
    var memberSearch by remember { mutableStateOf("") }
    var showChats by remember { mutableStateOf(false) }
    var showMembers by remember { mutableStateOf(false) }
    var limit by remember { mutableStateOf(current.limit.toString()) }
    var include by remember { mutableStateOf(current.includeKeywords.joinToString("，")) }
    var exclude by remember { mutableStateOf(current.excludeKeywords.joinToString("，")) }
    var start by remember { mutableStateOf(current.startTimeMs?.let(::formatTime).orEmpty()) }
    var end by remember { mutableStateOf(current.endTimeMs?.let(::formatTime).orEmpty()) }
    var quick by remember { mutableStateOf(0L) }
    var alias by remember { mutableStateOf<AliasTarget?>(null) }
    var editMembers by remember { mutableStateOf(false) }
    val selectedChat = available.firstOrNull { current.scopes.singleOrNull() == it.scope }
    val selectedGroup = selectedChat?.takeIf { it.kind == "group" }
    val matchingChats = available.filter { it.name.contains(conversationSearch, true) }
    val visibleChats = if (showChats) matchingChats else matchingChats.filterIndexed { position, chat ->
        position < 6 || chat.scope in current.scopes
    }
    val matchingMembers = model.members.filter { it.name.contains(memberSearch, true) }
    val visibleMembers = if (showMembers) matchingMembers else matchingMembers.filterIndexed { position, member ->
        position < 6 || member.scope in current.senders
    }

    fun changeScope(value: Query) = model.updateScope(value.copy(scopes = emptyList(), senders = emptyList()))

    Page {
        Text("${source.status.label} · ${source.status.messageCount} 条消息", style = MaterialTheme.typography.bodyMedium)
        Section("聊天范围")
        Choices {
            Choice("全部平台", current.platforms.isEmpty()) { changeScope(current.copy(platforms = emptyList(), accountId = null, accountPlatform = null)) }
            source.accounts.map(Account::platform).distinct().forEach { platform ->
                Choice(platformLabel(platform), platform in current.platforms) {
                    changeScope(current.copy(platforms = current.platforms.toggle(platform), accountId = null, accountPlatform = null))
                }
            }
        }
        Choices {
            Choice("全部账号", current.accountId == null) { changeScope(current.copy(accountId = null, accountPlatform = null)) }
            accounts.forEach {
                Choice("${it.name} · ${platformLabel(it.platform)}", current.accountId == it.id && current.accountPlatform == it.platform) {
                    changeScope(current.copy(accountId = it.id, accountPlatform = it.platform))
                }
            }
        }
        Choices {
            Choice("全部会话类型", current.kinds.isEmpty()) { changeScope(current.copy(kinds = emptyList())) }
            Choice("群聊", "group" in current.kinds) { changeScope(current.copy(kinds = current.kinds.toggle("group"))) }
            Choice("私聊", "direct" in current.kinds) { changeScope(current.copy(kinds = current.kinds.toggle("direct"))) }
        }
        Field(conversationSearch, { conversationSearch = it; showChats = false }, "搜索会话")
        Choices {
            Choice("全部匹配会话", current.scopes.isEmpty()) { model.updateScope(current.copy(scopes = emptyList(), senders = emptyList())) }
            visibleChats.forEach { conversation ->
                val prefix = if (conversation.pinned) "置顶 · " else ""
                Choice("${prefix}${conversation.name} · ${platformLabel(conversation.platform)}", conversation.scope in current.scopes) {
                    model.updateScope(current.copy(scopes = current.scopes.toggle(conversation.scope), senders = emptyList()))
                }
            }
        }
        if (showChats || matchingChats.size > visibleChats.size) TextButton(onClick = { showChats = !showChats }) {
            Text(if (showChats) "收起会话" else "展开其余 ${matchingChats.size - visibleChats.size} 个会话")
        }
        if (selectedChat != null) {
            Choices {
                OutlinedButton(
                    onClick = { model.setChatPreferences(selectedChat, pinned = !selectedChat.pinned) }, enabled = !model.busy,
                ) { Text(if (selectedChat.pinned) "取消置顶" else "置顶会话") }
                if (selectedGroup != null) {
                    OutlinedButton(
                        onClick = { model.setChatPreferences(selectedGroup, favorite = !selectedGroup.favorite) }, enabled = !model.busy,
                    ) { Text(if (selectedGroup.favorite) "取消收藏" else "收藏群聊") }
                    OutlinedButton(onClick = { alias = AliasTarget(selectedGroup.scope, null, selectedGroup.name) }) { Text("修改群名称") }
                    OutlinedButton(onClick = { editMembers = true }) { Text("群成员备注") }
                }
            }
        }
        Field(memberSearch, { memberSearch = it; showMembers = false }, "搜索成员")
        Choices {
            Choice("全部成员", current.senders.isEmpty()) { model.query = current.copy(senders = emptyList()) }
            visibleMembers.forEach { member ->
                val account = source.accounts.firstOrNull { it.platform == member.platform && it.id == member.accountId }
                val label = if (accounts.size > 1) "${member.name} · ${account?.name ?: platformLabel(member.platform)}" else member.name
                Choice(label, member.scope in current.senders) { model.query = current.copy(senders = current.senders.toggle(member.scope)) }
            }
        }
        if (showMembers || matchingMembers.size > visibleMembers.size) TextButton(onClick = { showMembers = !showMembers }) {
            Text(if (showMembers) "收起成员" else "展开其余 ${matchingMembers.size - visibleMembers.size} 名成员")
        }
        HorizontalDivider()
        Section("时间和消息")
        Choices {
            for ((hours, label) in listOf(1L to "1 小时", 6L to "6 小时", 24L to "24 小时", 168L to "7 天", 720L to "30 天")) {
                Choice(label, quick == hours) {
                    quick = if (quick == hours) 0 else hours
                    start = ""; end = ""
                }
            }
        }
        Field(start, { start = it; quick = 0 }, "开始时间  yyyy-MM-dd HH:mm")
        Field(end, { end = it; quick = 0 }, "结束时间  yyyy-MM-dd HH:mm")
        Toggle("从上次成功分析之后继续", current.sinceLast) { model.query = current.copy(sinceLast = it) }
        Choices {
            for (count in listOf(100, 500, 1000)) Choice("$count 条", limit == count.toString()) { limit = count.toString() }
        }
        Field(limit, { limit = it }, "最多消息数", numeric = true)
        Choices {
            Choice("文本", current.includeText) { model.query = current.copy(includeText = !current.includeText) }
            Choice("图片", current.includeImages) { model.query = current.copy(includeImages = !current.includeImages) }
            Choice("系统消息", current.includeSystem) { model.query = current.copy(includeSystem = !current.includeSystem) }
        }
        Toggle("包含本人消息", current.includeSelf) { model.query = current.copy(includeSelf = it) }
        Field(include, { include = it }, "包含关键词（逗号分隔）")
        Field(exclude, { exclude = it }, "排除关键词（逗号分隔）")
        Button(
            enabled = !model.busy, modifier = Modifier.fillMaxWidth(),
            onClick = {
                try {
                    val now = System.currentTimeMillis()
                    val next = current.copy(
                        startTimeMs = if (quick > 0) now - quick * 3_600_000 else parseTime(start),
                        endTimeMs = if (quick > 0) now else parseTime(end),
                        limit = limit.toIntOrNull() ?: error("请输入有效的消息条数"),
                        includeKeywords = splitWords(include), excludeKeywords = splitWords(exclude),
                    )
                    model.query = next
                    model.prepare(next)
                } catch (error: Exception) { model.message = error.message ?: "检查筛选条件" }
            },
        ) { Text("预览消息") }
    }
    if (editMembers && selectedGroup != null) {
        var search by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { editMembers = false },
            title = { Text("选择群成员") },
            text = {
                Column {
                    Field(search, { search = it }, "搜索成员")
                    Column(Modifier.heightIn(max = 320.dp).verticalScroll(rememberScrollState())) {
                        model.members.filter { it.name.contains(search, ignoreCase = true) }.take(60).forEach { member ->
                            TextButton(onClick = {
                                editMembers = false
                                alias = AliasTarget(selectedGroup.scope, member.id, member.name)
                            }) { Text(member.name) }
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { editMembers = false }) { Text("取消") } },
        )
    }
    alias?.let { target ->
        var name by remember(target) { mutableStateOf(target.current) }
        AlertDialog(
            onDismissRequest = { alias = null },
            title = { Text(if (target.sender == null) "自定义群名称" else "自定义成员备注") },
            text = { Field(name, { name = it }, "名称") },
            confirmButton = {
                TextButton(onClick = {
                    alias = null
                    model.saveAlias(target.scope, target.sender, name)
                }, enabled = name.trim().isNotEmpty()) { Text("保存") }
            },
            dismissButton = {
                Row {
                    TextButton(onClick = { alias = null }) { Text("取消") }
                    TextButton(onClick = { alias = null; model.saveAlias(target.scope, target.sender, "") }) {
                        Text("恢复原名")
                    }
                }
            },
        )
    }
}

private fun splitWords(text: String) = text.split(',', '，').map(String::trim).filter(String::isNotEmpty)

private val timeFormat = DateTimeFormatter.ofPattern("uuuu-MM-dd HH:mm", Locale.ROOT).withResolverStyle(ResolverStyle.STRICT)
internal fun formatTime(millis: Long) = timeFormat.format(Instant.ofEpochMilli(millis).atZone(ZoneId.systemDefault()))

private fun parseTime(text: String): Long? {
    if (text.isBlank()) return null
    return try { LocalDateTime.parse(text.trim(), timeFormat).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli() }
    catch (_: Exception) { error("时间格式为 yyyy-MM-dd HH:mm") }
}

@Composable
private fun PreviewScreen(model: AnalyzerModel) {
    val info = model.preview ?: return
    val profile = model.profiles.firstOrNull { it.id == model.selectedProfileId }
    var confirm by remember { mutableStateOf(false) }
    var picture by remember { mutableStateOf<Pair<Int, Int>?>(null) }
    Page {
        ElevatedCard(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                Text("${info.messageCount} 条消息 · ${info.participantCount} 名发送者 · ${info.imageCount} 张图片", style = MaterialTheme.typography.titleMedium)
                Text("${formatTime(info.startTimeMs)} 至 ${formatTime(info.endTimeMs)}", style = MaterialTheme.typography.bodySmall)
                Text("消息预估 ${info.estimatedTokens} Token，包含图片估算")
            }
        }
        Section("模型与提示词")
        if (model.profiles.isEmpty()) {
            Text("配置模型后即可发送预览中的聊天内容。")
            OutlinedButton(onClick = { model.openProviders(Screen.Preview) }) { Text("添加模型") }
        } else {
            Choices {
                model.profiles.forEach { value ->
                    Choice(value.name, value.id == model.selectedProfileId) { model.selectedProfileId = value.id }
                }
            }
        }
        Choices {
            model.templates.forEach { value ->
                Choice(value.name, value.id == model.selectedTemplateId) { model.selectedTemplateId = value.id }
            }
        }
        if (model.defaultScope() != null && profile != null) {
            TextButton(onClick = { model.saveConversationDefaults() }, enabled = !model.busy) { Text("设为此群聊的默认模型与模板") }
        }
        model.priorReport?.let { previous ->
            Toggle("与 ${formatTime(previous.completedMs)} 的报告合并", model.mergePrevious) { model.mergePrevious = it }
        }
        Field(model.instruction, { model.instruction = it }, "附加要求", lines = 2)
        if (info.imageCount > 0) Toggle("跳过图片内容", model.skipImages) { model.skipImages = it }
        Toggle("保留所用消息的文本快照", model.snapshot) { model.snapshot = it }
        Toggle("复用相同请求中已成功的分块", model.reusePrevious) { model.reusePrevious = it }
        Button(
            onClick = { confirm = true }, enabled = !model.busy && profile != null,
            modifier = Modifier.fillMaxWidth(),
        ) { Text("开始分析") }
        Section("将使用的消息")
        model.rows.forEachIndexed { rowIndex, row ->
            MessageCard(row) { image -> picture = model.page * AnalyzerModel.PAGE_SIZE + rowIndex to image }
        }
        val pages = (info.messageCount + AnalyzerModel.PAGE_SIZE - 1) / AnalyzerModel.PAGE_SIZE
        if (pages > 1) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                TextButton(onClick = { model.loadPage(model.page - 1) }, enabled = model.page > 0 && !model.busy) { Text("上一页") }
                Text("${model.page + 1} / $pages")
                TextButton(onClick = { model.loadPage(model.page + 1) }, enabled = model.page + 1 < pages && !model.busy) { Text("下一页") }
            }
        }
    }
    if (confirm && profile != null) {
        val host = Uri.parse(profile.baseUrl).host ?: profile.baseUrl
        AlertDialog(
            onDismissRequest = { confirm = false },
            title = { Text("提交给 $host") },
            text = { Text("模型 ${profile.model} 将接收所选 ${info.messageCount} 条聊天消息及相关元数据。图片：${if (model.skipImages) "跳过" else "最多 ${info.imageCount} 张"}。${if (model.mergePrevious) " 同时发送所选旧报告。" else ""} 请求可能产生费用。") },
            confirmButton = { Button(onClick = { confirm = false; model.start(fromPreview = true) }) { Text("确认发送") } },
            dismissButton = { TextButton(onClick = { confirm = false }) { Text("取消") } },
        )
    }
    picture?.let { (row, image) -> PictureDialog(model, row, image) { picture = null } }
}

@Composable
internal fun MessageCard(item: Row, image: ((Int) -> Unit)? = null) {
    OutlinedCard(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
            Text("${item.reference} · ${item.sender}", style = MaterialTheme.typography.titleSmall)
            Text("${platformLabel(item.scope.platform)} · ${formatTime(item.timestampMs)}", style = MaterialTheme.typography.bodySmall)
            if (item.replyTo != null) Text("引用 ${item.replyTo}", style = MaterialTheme.typography.bodySmall)
            if (item.text.isNotEmpty()) Text(item.text)
            if (item.imageCount > 0 && image != null) {
                Choices {
                    repeat(item.imageCount) { number -> TextButton(onClick = { image(number) }) { Text("查看图片 ${number + 1}") } }
                }
            } else if (item.imageCount > 0) Text("原消息有 ${item.imageCount} 张图片")
        }
    }
}

@Composable
private fun PictureDialog(model: AnalyzerModel, row: Int, image: Int, close: () -> Unit) {
    var bitmap by remember { mutableStateOf<android.graphics.Bitmap?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(row, image) {
        try { bitmap = model.image(row, image) }
        catch (failure: kotlinx.coroutines.CancellationException) { throw failure }
        catch (failure: Exception) { error = failure.message }
    }
    AlertDialog(
        onDismissRequest = close, title = { Text("消息图片") },
        text = {
            val displayed = bitmap
            if (displayed != null) Image(displayed.asImageBitmap(), "消息图片", Modifier.fillMaxWidth().heightIn(max = 340.dp))
            else if (error != null) Text(error.orEmpty())
            else CircularProgressIndicator()
        },
        confirmButton = { TextButton(onClick = close) { Text("关闭") } },
    )
}

@Composable
private fun Running(model: AnalyzerModel) {
    val state = model.progress ?: Progress("pending")
    val labels = mapOf(
        "pending" to "等待启动", "reading" to "读取预览数据", "preparing" to "准备分析",
        "analyzing" to "调用模型", "merging" to "综合分块结果", "completed" to "已完成",
        "failed" to "分析失败", "cancelled" to "分析已取消",
    )
    Page {
        Text(labels[state.stage] ?: state.stage, style = MaterialTheme.typography.headlineSmall)
        if (state.total > 0) {
            LinearProgressIndicator(progress = { (state.completed.toFloat() / state.total).coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth())
            Text("完成 ${state.completed} / ${state.total}")
        } else if (model.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        if (state.error != null) Text(state.error, color = MaterialTheme.colorScheme.error)
        if (state.text.isNotBlank()) Text(state.text)
        if (model.busy) OutlinedButton(onClick = model::cancel) { Text("取消分析") }
        else if (model.retryAvailable) Button(onClick = { model.start(retry = true) }) { Text("继续并复用成功分块") }
    }
}

@Composable
private fun History(model: AnalyzerModel) {
    var term by remember { mutableStateOf("") }
    var remove by remember { mutableStateOf<Report?>(null) }
    Page {
        Field(term, { term = it }, "搜索报告")
        val matches = model.history.filter { term.isBlank() || it.text.contains(term, true) || it.model.contains(term, true) || it.profileName.contains(term, true) }
        if (matches.isEmpty()) Text(if (term.isBlank()) "还没有分析报告" else "找不到匹配报告")
        matches.forEach { report ->
            ReportCard(report, onDelete = { remove = report }) { model.report(report.id) }
        }
    }
    remove?.let { report ->
        AlertDialog(
            onDismissRequest = { remove = null }, title = { Text("删除这份报告？") },
            confirmButton = { TextButton(onClick = { remove = null; model.deleteReport(report.id) }) { Text("删除") } },
            dismissButton = { TextButton(onClick = { remove = null }) { Text("取消") } },
        )
    }
}

@Composable
private fun ReportCard(report: Report, onDelete: (() -> Unit)? = null, open: () -> Unit) {
    OutlinedCard(onClick = open, modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
            Text("${report.profileName} · ${report.model}", style = MaterialTheme.typography.titleSmall)
            Text("${formatTime(report.completedMs)} · ${report.preview.messageCount} 条消息", style = MaterialTheme.typography.bodySmall)
            Text(report.text, maxLines = 2, overflow = TextOverflow.Ellipsis)
            if (onDelete != null) TextButton(onClick = onDelete) { Text("删除报告") }
        }
    }
}

@Composable
private fun ResultScreen(model: AnalyzerModel) {
    val report = model.report ?: return
    val context = LocalContext.current
    var reference by remember { mutableStateOf<Row?>(null) }
    var question by remember { mutableStateOf("") }
    var followUp by remember { mutableStateOf(false) }
    var exportText by remember { mutableStateOf("") }
    val export = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        if (uri != null) model.export(uri, exportText)
    }
    Page {
        Text("${report.profileName} · ${report.model}", style = MaterialTheme.typography.titleMedium)
        Text("${report.preview.messageCount} 条消息 · ${report.requests} 次请求 · ${report.durationMs / 1000.0} 秒")
        UsageLine(report)
        Choices {
            TextButton(onClick = { copy(context, "Chat Analyzer 报告", report.text) }) { Text("复制") }
            TextButton(onClick = { share(context, report.text) }) { Text("分享") }
            for (suffix in listOf("md", "txt", "json")) {
                TextButton(onClick = {
                    exportText = if (suffix == "json") fileCodec.encodeToString(report) else report.text
                    export.launch("chat-analysis-${report.id.take(8)}.$suffix")
                }) { Text("导出 ${suffix.uppercase()}") }
            }
        }
        HorizontalDivider()
        MarkdownReport(report.text) { id ->
            val saved = report.snapshot?.firstOrNull { it.reference == id }
            if (saved != null) reference = saved
            else if (report.id == model.liveReportId) {
                model.lookupRow(id) { reference = it }
            } else model.message = "这份报告未保留消息快照，请重新导入原数据查看。"
        }
        if (report.id == model.liveReportId) {
            HorizontalDivider()
            Field(question, { question = it }, "基于聊天与报告继续提问", lines = 2)
            Button(onClick = { followUp = true }, enabled = question.isNotBlank() && !model.busy) { Text("继续提问") }
        }
    }
    if (followUp) AlertDialog(
        onDismissRequest = { followUp = false }, title = { Text("发送后续问题？") },
        text = { Text("将向 ${report.profileName} 重新发送消息范围及报告，可能产生费用。") },
        confirmButton = { Button(onClick = { followUp = false; model.start(followUp = question) }) { Text("确认发送") } },
        dismissButton = { TextButton(onClick = { followUp = false }) { Text("取消") } },
    )
    reference?.let { row ->
        AlertDialog(
            onDismissRequest = { reference = null }, title = { Text("原始消息 ${row.reference}") },
            text = { Column(Modifier.heightIn(max = 480.dp).verticalScroll(rememberScrollState())) { MessageCard(row) } },
            confirmButton = { TextButton(onClick = { reference = null }) { Text("关闭") } },
        )
    }
}

internal fun copy(context: Context, label: String, text: String) {
    (context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(ClipData.newPlainText(label, text))
}

internal fun share(context: Context, text: String) {
    val intent = Intent(Intent.ACTION_SEND).apply { type = "text/plain"; putExtra(Intent.EXTRA_TEXT, text) }
    context.startActivity(Intent.createChooser(intent, "分享分析报告"))
}

@Composable
private fun UsageLine(report: Report) {
    val usage = report.usage
    Text(
        "实际 Token · 输入 ${usage.input ?: "未知"} · 缓存 ${usage.cached ?: "未知"} · 输出 ${usage.output ?: "未知"} · 推理 ${usage.reasoning ?: "未知"}",
        style = MaterialTheme.typography.bodySmall,
    )
    if (report.cost != null) Text("估算费用 ${report.currency} ${String.format(Locale.ROOT, "%.4f", report.cost)}")
    if (report.reusedChunks > 0) Text("已复用 ${report.reusedChunks} 个分块。本次用量仅统计新请求。")
}
