package com.guzhengsvt.chatanalyzer

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp

@Composable
internal fun AgentScreen(model: AnalyzerModel) {
    var draft by rememberSaveable { mutableStateOf("") }
    var modelsOpen by remember { mutableStateOf(false) }
    val turns = model.agentTurns
    val list = rememberLazyListState()
    val profile = model.profiles.firstOrNull { it.id == model.selectedProfileId }
    val focus = LocalFocusManager.current
    val ready = draft.isNotBlank() && profile != null && !model.busy && model.index != null
    fun send() {
        if (!ready) return
        model.askAgent(draft.trim())
        draft = ""
        focus.clearFocus()
    }
    LaunchedEffect(turns) {
        if (turns.isNotEmpty()) list.scrollToItem(turns.lastIndex)
    }

    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween) {
            Box(Modifier.weight(1f)) {
                TextButton(enabled = !model.busy, onClick = {
                    if (profile == null) model.openProviders(Screen.Agent) else modelsOpen = true
                }) { Text(profile?.name ?: "添加模型", maxLines = 1) }
                DropdownMenu(expanded = modelsOpen, onDismissRequest = { modelsOpen = false }) {
                    model.profiles.forEach {
                        DropdownMenuItem(text = { Text(it.name) }, onClick = {
                            model.selectedProfileId = it.id
                            modelsOpen = false
                        })
                    }
                }
            }
            if (turns.isNotEmpty()) TextButton(enabled = !model.agentActive, onClick = {
                model.clearAgent()
                draft = ""
            }) { Text("新会话") }
        }
        HorizontalDivider()
        LazyColumn(
            modifier = Modifier.weight(1f).fillMaxWidth(),
            state = list,
            contentPadding = PaddingValues(vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (turns.isEmpty()) item {
                Text(if (model.index == null) "请先在首页导入聊天记录。" else
                    "问某个群或私聊发生了什么，也可以继续追问。例如「315 昨天聊了什么？」")
            }
            items(turns) { turn ->
                Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Surface(
                        modifier = Modifier.align(Alignment.End).widthIn(max = 480.dp),
                        color = MaterialTheme.colorScheme.secondaryContainer,
                        shape = MaterialTheme.shapes.medium,
                    ) { Text(turn.question, Modifier.padding(12.dp)) }
                    turn.error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                    turn.reply?.let { reply ->
                        if (reply.conversations.isNotEmpty()) Text(
                            reply.conversations.joinToString("、"),
                            style = MaterialTheme.typography.labelMedium,
                        )
                        reply.preview?.let {
                            val cap = if (reply.rows.isEmpty() && it.messageCount == 5000) "（已达 5,000 条上限）" else ""
                            Text("${it.messageCount} 条文本$cap · ${formatTime(it.startTimeMs)} 至 ${formatTime(it.endTimeMs)}",
                                style = MaterialTheme.typography.bodySmall)
                        }
                        MarkdownReport(reply.text)
                        reply.rows.forEach { MessageCard(it) }
                    }
                }
            }
        }
        if (model.agentActive) LinearProgressIndicator(Modifier.fillMaxWidth())
        Text("提问会发送至所选模型。生成总结或回答时，也会发送匹配的聊天文本。",
            style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(vertical = 5.dp))
        Row(
            Modifier.fillMaxWidth().padding(bottom = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OutlinedTextField(
                draft, { draft = it },
                modifier = Modifier.weight(1f),
                label = { Text("询问聊天记录") },
                maxLines = 3,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                keyboardActions = KeyboardActions(onSend = { send() }),
            )
            if (model.agentActive) {
                TextButton(onClick = model::cancel) { Text("取消查询") }
            } else {
                Button(enabled = ready, onClick = ::send) { Text("发送") }
            }
        }
    }
}
