package com.guzhengsvt.chatanalyzer

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.serialization.json.JsonObject

@Composable
internal fun SettingsScreen(model: AnalyzerModel) {
    Page {
        for ((screen, title) in listOf(
            Screen.SettingsData to "导入与数据",
            Screen.SettingsAnalysis to "模型与分析",
            Screen.Templates to "提示词模板",
            Screen.SettingsAppearance to "外观",
            Screen.SettingsUsage to "模型用量",
        )) {
            OutlinedButton(onClick = { model.navigate(screen) }, modifier = Modifier.fillMaxWidth()) { Text(title) }
        }
        Text("Chat Analyzer 0.1.5", style = MaterialTheme.typography.bodySmall)
    }
}

@Composable
internal fun AnalysisSettings(model: AnalyzerModel) {
    Page {
        OutlinedButton(onClick = { model.openProviders(Screen.SettingsAnalysis) }) { Text("模型提供商（${model.profiles.size}）") }
        Section("分块请求并发")
        Choices {
            for (number in 1..4) Choice(number.toString(), model.concurrency == number) { model.setting("concurrency", number.toString()) }
        }
    }
}

@Composable
internal fun AppearanceSettings(model: AnalyzerModel) {
    Page {
        Section("主题")
        Choices {
            for ((key, label) in listOf("system" to "跟随系统", "light" to "浅色", "dark" to "深色")) {
                Choice(label, model.theme == key) { model.setting("theme", key) }
            }
        }
    }
}

@Composable
internal fun DataSettings(model: AnalyzerModel) {
    var enableAuto by remember { mutableStateOf(false) }
    var pending by remember { mutableStateOf<DeleteData?>(null) }
    val actions = listOf(
        DeleteData.OlderGroups to "删除七天前的群聊消息",
        DeleteData.AllChats to "删除全部导入消息",
        DeleteData.AllReports to "删除全部分析报告",
    )
    Page {
        Toggle("启动时自动读取本机原库", model.autoSync, enabled = !model.busy) { checked ->
            if (checked) enableAuto = true else model.setting("auto_import_native", "false")
        }
        Text("聊天消息以明文保存在本应用的私有 SQLite 数据库中。发送模型请求前会单独确认。")
        for ((action, title) in actions) {
            OutlinedButton(onClick = { pending = action }, enabled = !model.busy, modifier = Modifier.fillMaxWidth()) { Text(title) }
        }
        OutlinedButton(onClick = model::clearRetries, enabled = !model.busy) { Text("清理中间摘要") }
    }
    if (enableAuto) {
        AlertDialog(
            onDismissRequest = { enableAuto = false },
            title = { Text("启动时自动读取本机原库") },
            text = { Text("每次启动应用时，通过已授权的 Root 会话读取本机匹配的 QQ 和微信原库，并增量导入。") },
            confirmButton = { TextButton(onClick = { enableAuto = false; model.setting("auto_import_native", "true") }) { Text("开启") } },
            dismissButton = { TextButton(onClick = { enableAuto = false }) { Text("取消") } },
        )
    }
    pending?.let { action ->
        val detail = when (action) {
            DeleteData.OlderGroups -> "从应用聊天库删除七天前的群聊消息。随后同步将跳过这一批旧群聊消息。"
            DeleteData.AllChats -> "从应用聊天库删除全部导入消息和自定义名称。下次同步可重新导入仍在原库中的消息。"
            DeleteData.AllReports -> "删除本应用保存的全部分析报告、附带的文本快照和分析进度。"
        }
        AlertDialog(
            onDismissRequest = { pending = null },
            title = { Text(actions.first { it.first == action }.second) },
            text = { Text(detail) },
            confirmButton = { TextButton(onClick = { pending = null; model.deleteData(action) }) { Text("确认删除") } },
            dismissButton = { TextButton(onClick = { pending = null }) { Text("取消") } },
        )
    }
}

@Composable
internal fun UsageSettings(model: AnalyzerModel) {
    Page {
        if (model.history.isEmpty()) Text("暂无模型用量")
        else {
            val records = model.history
            Text("${records.size} 份报告 · ${records.sumOf { it.requests }} 次已记录请求")
            val knownInput = records.mapNotNull { it.usage.input }
            val knownOutput = records.mapNotNull { it.usage.output }
            Text("已知输入 Token ${knownInput.sum()} · 已知输出 Token ${knownOutput.sum()}")
            records.filter { it.cost != null }.groupBy { it.currency }.forEach { (currency, group) ->
                Text("已记录费用估算 $currency ${"%.4f".format(java.util.Locale.ROOT, group.sumOf { it.cost ?: 0.0 })}")
            }
        }
    }
}

@Composable
internal fun ProvidersScreen(model: AnalyzerModel) {
    var editing by remember { mutableStateOf<Profile?>(null) }
    var remove by remember { mutableStateOf<Profile?>(null) }
    var exportData by remember { mutableStateOf("") }
    val export = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        if (uri != null) model.export(uri, exportData)
    }
    val import = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) model.readConfig(uri) { content ->
            editing = codec.decodeFromString<Profile>(content).copy(id = "", credentialRef = null)
        }
    }

    if (editing != null) {
        key(editing) {
            ProfileEditor(model, editing ?: return) { editing = null }
        }
        return
    }
    Page {
        Button(onClick = { editing = Profile() }, enabled = !model.busy) { Text("添加模型配置") }
        Text("每份配置对应一个模型。为同一个提供商添加多个模型时，可以复制现有配置。")
        TextButton(onClick = { import.launch(arrayOf("application/json", "text/plain")) }, enabled = !model.busy) { Text("导入模型配置") }
        model.profiles.forEach { profile ->
            ElevatedCard(Modifier.fillMaxWidth()) {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(profile.name, style = MaterialTheme.typography.titleMedium)
                    Text("${profile.model} · ${protocolName(profile.protocol)}")
                    Text(android.net.Uri.parse(profile.baseUrl).host ?: profile.baseUrl, style = MaterialTheme.typography.bodySmall)
                    Choices {
                        TextButton(onClick = { editing = profile }) { Text("编辑") }
                        TextButton(onClick = { editing = profile.copy(id = "", credentialRef = null, name = "${profile.name} 副本") }) { Text("复制配置") }
                        TextButton(onClick = {
                            exportData = fileCodec.encodeToString(profile.copy(id = "", credentialRef = null))
                            export.launch("chat-analyzer-model.json")
                        }) { Text("导出配置") }
                        TextButton(onClick = { remove = profile }) { Text("删除") }
                    }
                }
            }
        }
    }
    remove?.let { profile ->
        AlertDialog(
            onDismissRequest = { remove = null },
            title = { Text("删除 ${profile.name}？") },
            confirmButton = { TextButton(onClick = { remove = null; model.deleteProfile(profile.id) }) { Text("删除") } },
            dismissButton = { TextButton(onClick = { remove = null }) { Text("取消") } },
        )
    }
}

private val reasoningLevels = linkedMapOf(
    null to "模型默认",
    "none" to "关闭 (none)",
    "minimal" to "极低 (minimal)",
    "low" to "低 (low)",
    "medium" to "中 (medium)",
    "high" to "高 (high)",
    "xhigh" to "很高 (xhigh)",
    "max" to "最高 (max)",
)

private fun protocolName(protocol: String) = if (protocol == "openai_responses") "OpenAI Responses" else "OpenAI Chat Completions"

@Composable
private fun ProfileEditor(model: AnalyzerModel, profile: Profile, close: () -> Unit) {
    var name by remember { mutableStateOf(profile.name) }
    var url by remember { mutableStateOf(profile.baseUrl) }
    var id by remember { mutableStateOf(profile.model) }
    var protocol by remember { mutableStateOf(profile.protocol) }
    var key by remember { mutableStateOf("") }
    var headers by remember { mutableStateOf("") }
    var replaceSecrets by remember { mutableStateOf(profile.id.isEmpty()) }
    var context by remember { mutableStateOf(profile.contextWindow.toString()) }
    var max by remember { mutableStateOf(profile.maxOutputTokens?.toString().orEmpty()) }
    var timeout by remember { mutableStateOf(profile.timeoutSeconds.toString()) }
    var vision by remember { mutableStateOf(profile.vision) }
    var streaming by remember { mutableStateOf(profile.stream) }
    var reasoning by remember { mutableStateOf(profile.reasoning) }
    var effort by remember { mutableStateOf(profile.reasoningEffort) }
    var effortMenu by remember { mutableStateOf(false) }
    var lan by remember { mutableStateOf(profile.allowLanHttp) }
    var proxy by remember { mutableStateOf(profile.proxy.orEmpty()) }
    var parameters by remember { mutableStateOf(fileCodec.encodeToString(profile.parameters)) }
    var extra by remember { mutableStateOf(fileCodec.encodeToString(profile.extraBody)) }
    var currency by remember { mutableStateOf(profile.prices?.currency ?: "CNY") }
    var inputPrice by remember { mutableStateOf(profile.prices?.input?.toString().orEmpty()) }
    var cachePrice by remember { mutableStateOf(profile.prices?.cachedInput?.toString().orEmpty()) }
    var outputPrice by remember { mutableStateOf(profile.prices?.output?.toString().orEmpty()) }
    var confirmTest by remember { mutableStateOf<String?>(null) }
    var modelSearch by remember { mutableStateOf("") }
    LaunchedEffect(Unit) { model.resetConnection() }

    fun value(forList: Boolean = false): Profile {
        val pricing = if (inputPrice.isBlank() && cachePrice.isBlank() && outputPrice.isBlank()) null else {
            Prices(currency, inputPrice.toDoubleOrNull() ?: error("输入单价无效"),
                if (cachePrice.isBlank()) null else cachePrice.toDoubleOrNull() ?: error("缓存单价无效"),
                outputPrice.toDoubleOrNull() ?: error("输出单价无效"))
        }
        val modelId = if (forList && id.isBlank()) "model-discovery" else id.trim()
        return profile.copy(
            name = name.trim(), baseUrl = url.trim(), model = modelId, protocol = protocol,
            contextWindow = context.toIntOrNull() ?: error("上下文长度无效"),
            maxOutputTokens = if (max.isBlank()) null else max.toIntOrNull() ?: error("输出长度无效"),
            timeoutSeconds = timeout.toLongOrNull() ?: error("超时时间无效"),
            vision = vision, stream = streaming, reasoning = reasoning, reasoningEffort = effort,
            allowLanHttp = lan, proxy = proxy.trim().ifEmpty { null },
            parameters = if (parameters.isBlank()) JsonObject(emptyMap()) else codec.decodeFromString(parameters),
            extraBody = if (extra.isBlank()) JsonObject(emptyMap()) else codec.decodeFromString(extra),
            prices = pricing,
        )
    }

    fun credentials(): Credential? {
        if (!replaceSecrets) return null
        return Credential(key.trim(), if (headers.isBlank()) emptyMap() else codec.decodeFromString<Map<String, String>>(headers))
    }

    fun perform(action: () -> Unit) {
        try { action() } catch (_: kotlinx.serialization.SerializationException) {
            model.message = "附加参数或请求头须为有效的 JSON 对象"
        } catch (error: Exception) { model.message = error.message ?: "模型配置无效" }
    }

    Page {
        Section(if (profile.id.isEmpty()) "添加模型" else "编辑模型")
        Field(name, { name = it }, "配置名称")
        Choices {
            for (option in listOf("openai_chat_completions", "openai_responses")) {
                Choice(protocolName(option), protocol == option) { protocol = option }
            }
        }
        Field(url, { url = it }, "Base URL（例如 https://example.com/v1）")
        Field(id, { id = it }, "Model ID")
        if (profile.id.isNotEmpty()) Toggle("替换或清空已保存凭证", replaceSecrets) { replaceSecrets = it }
        if (replaceSecrets) {
            OutlinedTextField(
                key, { key = it }, Modifier.fillMaxWidth(), label = { Text("API Key（可选）") }, singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
            )
            OutlinedTextField(
                headers, { headers = it }, Modifier.fillMaxWidth(), label = { Text("附加请求头 JSON（可选，加密）") },
                singleLine = true, visualTransformation = PasswordVisualTransformation(),
            )
        }
        Choices {
            TextButton(onClick = { perform { model.connection(value(true), credentials(), false, list = true) } }, enabled = !model.busy) { Text("获取模型列表") }
            TextButton(onClick = { confirmTest = "text" }, enabled = !model.busy) { Text("测试连接") }
            TextButton(onClick = { confirmTest = "vision" }, enabled = vision && !model.busy) { Text("测试图片") }
        }
        if (model.remoteModels.isNotEmpty()) {
            Field(modelSearch, { modelSearch = it }, "搜索远程模型")
            Choices {
                model.remoteModels.filter { it.contains(modelSearch, true) }.take(30).forEach { item ->
                    Choice(item, id == item) { id = item }
                }
            }
        }
        model.testMessage?.let { Text(it, style = MaterialTheme.typography.bodySmall) }
        HorizontalDivider()
        Section("能力与参数")
        Toggle("支持图片输入", vision) { vision = it }
        Toggle("启用流式输出", streaming) { streaming = it }
        Box {
            OutlinedButton(onClick = { effortMenu = true }, modifier = Modifier.fillMaxWidth()) {
                Text("推理等级 · ${reasoningLevels[effort] ?: effort}")
            }
            DropdownMenu(expanded = effortMenu, onDismissRequest = { effortMenu = false }) {
                for ((level, label) in reasoningLevels) {
                    DropdownMenuItem(text = { Text(label) }, onClick = {
                        effort = level
                        if (level == null) reasoning = false
                        effortMenu = false
                    })
                }
            }
        }
        if (reasoning && effort == null) Toggle("允许旧配置中的推理参数", reasoning) { reasoning = it }
        Text("请选择模型支持的推理等级。", style = MaterialTheme.typography.bodySmall)
        Field(context, { context = it }, "上下文 Token", numeric = true)
        Field(max, { max = it }, "最大输出 Token（可选）", numeric = true)
        Field(timeout, { timeout = it }, "超时秒数", numeric = true)
        Field(parameters, { parameters = it }, "模型参数 JSON（如 temperature）", lines = 2)
        Field(extra, { extra = it }, "附加请求体 JSON", lines = 2)
        Toggle("允许本机或私有 IP 的明文 HTTP", lan) { lan = it }
        Field(proxy, { proxy = it }, "HTTP 或 SOCKS5 代理（可选）")
        HorizontalDivider()
        Section("费用 · 每百万 Token")
        Choices {
            listOf("CNY", "USD").forEach { item -> Choice(item, currency == item) { currency = item } }
        }
        Field(inputPrice, { inputPrice = it }, "输入单价")
        Field(cachePrice, { cachePrice = it }, "缓存输入单价（可选）")
        Field(outputPrice, { outputPrice = it }, "输出单价")
        Button(
            onClick = { perform { model.saveProfile(value(), credentials(), close) } },
            enabled = !model.busy, modifier = Modifier.fillMaxWidth(),
        ) { Text("保存模型配置") }
        TextButton(onClick = close, enabled = !model.busy) { Text("取消编辑") }
    }
    confirmTest?.let { type ->
        AlertDialog(
            onDismissRequest = { confirmTest = null },
            title = { Text(if (type == "vision") "发送测试图片？" else "发送测试请求？") },
            text = { Text("仅发送内置测试内容。模型服务可能计费。") },
            confirmButton = { Button(onClick = {
                confirmTest = null
                perform { model.connection(value(), credentials(), type == "vision") }
            }) { Text("发送测试") } },
            dismissButton = { TextButton(onClick = { confirmTest = null }) { Text("取消") } },
        )
    }
}

@Composable
internal fun TemplatesScreen(model: AnalyzerModel) {
    var editing by remember { mutableStateOf<Template?>(null) }
    var reset by remember { mutableStateOf<Template?>(null) }
    var exportData by remember { mutableStateOf("") }
    val export = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        if (uri != null) model.export(uri, exportData)
    }
    val import = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) model.readConfig(uri) { content -> editing = codec.decodeFromString<Template>(content).copy(id = "") }
    }
    Page {
        Choices {
            Button(onClick = { editing = Template("", "", "") }) { Text("新建模板") }
            TextButton(onClick = { import.launch(arrayOf("application/json", "text/plain")) }) { Text("导入模板") }
        }
        for (template in model.templates) {
            OutlinedCard(Modifier.fillMaxWidth()) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(template.name, style = MaterialTheme.typography.titleMedium)
                    Text(template.body, maxLines = 2)
                    Choices {
                        TextButton(onClick = { editing = template }) { Text("编辑") }
                        TextButton(onClick = { editing = template.copy(id = "", name = "${template.name} 副本") }) { Text("复制") }
                        TextButton(onClick = {
                            exportData = fileCodec.encodeToString(template)
                            export.launch("chat-analyzer-template.json")
                        }) { Text("导出") }
                        TextButton(onClick = { reset = template }) { Text(if (template.id.length < 20) "恢复默认" else "删除") }
                    }
                }
            }
        }
    }
    editing?.let { template ->
        key(template) {
            var name by remember { mutableStateOf(template.name) }
            var body by remember { mutableStateOf(template.body) }
            AlertDialog(
                onDismissRequest = { if (!model.busy) editing = null },
                title = { Text("编辑提示词模板") },
                text = {
                    Column(Modifier.heightIn(max = 480.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Field(name, { name = it }, "模板名称")
                        Field(body, { body = it }, "提示词", lines = 5)
                        Text("变量示例 {{platform}}、{{message_count}}、{{user_instruction}}")
                    }
                },
                confirmButton = {
                    Button(onClick = { model.saveTemplate(template.copy(name = name, body = body)) { editing = null } }, enabled = !model.busy) { Text("保存模板") }
                },
                dismissButton = { TextButton(onClick = { editing = null }, enabled = !model.busy) { Text("取消") } },
            )
        }
    }
    reset?.let { template ->
        AlertDialog(
            onDismissRequest = { reset = null }, title = { Text(if (template.id.length < 20) "恢复内置模板？" else "删除自定义模板？") },
            confirmButton = { TextButton(onClick = { reset = null; model.restoreTemplate(template.id) }) { Text("确定") } },
            dismissButton = { TextButton(onClick = { reset = null }) { Text("取消") } },
        )
    }
}
