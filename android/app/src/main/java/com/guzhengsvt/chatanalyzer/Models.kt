package com.guzhengsvt.chatanalyzer

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject

internal val codec = Json { ignoreUnknownKeys = true; encodeDefaults = true }
internal val fileCodec = Json { ignoreUnknownKeys = true; prettyPrint = true; encodeDefaults = true }

@Serializable
internal data class Scope(
    val platform: String,
    @SerialName("account_id") val accountId: String,
    @SerialName("conversation_id") val conversationId: String,
)

@Serializable
internal data class Account(val id: String, val name: String, val platform: String)

@Serializable
internal data class Conversation(
    val id: String,
    @SerialName("account_id") val accountId: String,
    val platform: String,
    val name: String,
    val kind: String,
    @SerialName("latest_ms") val latestMs: Long? = null,
    val pinned: Boolean = false,
    val favorite: Boolean = false,
) {
    val scope get() = Scope(platform, accountId, id)
}

@Serializable
internal data class Member(
    val id: String, val name: String, val platform: String, @SerialName("account_id") val accountId: String,
    @SerialName("latest_ms") val latestMs: Long = 0,
) {
    val scope get() = SenderScope(platform, accountId, id)
}

@Serializable
internal data class SenderScope(
    val platform: String, @SerialName("account_id") val accountId: String, @SerialName("sender_id") val senderId: String,
)

@Serializable
internal data class SourceStatus(
    val label: String,
    @SerialName("message_count") val messageCount: Int,
    val attachments: Boolean,
)

@Serializable
internal data class SourceIndex(
    val status: SourceStatus,
    val accounts: List<Account>,
    val conversations: List<Conversation>,
    val members: List<Member>,
)

@Serializable
internal data class Query(
    val platforms: List<String> = emptyList(),
    @SerialName("account_id") val accountId: String? = null,
    @SerialName("account_platform") val accountPlatform: String? = null,
    val kinds: List<String> = emptyList(),
    val scopes: List<Scope> = emptyList(),
    val senders: List<SenderScope> = emptyList(),
    @SerialName("start_time_ms") val startTimeMs: Long? = null,
    @SerialName("end_time_ms") val endTimeMs: Long? = null,
    val limit: Int = 500,
    @SerialName("include_text") val includeText: Boolean = true,
    @SerialName("include_images") val includeImages: Boolean = false,
    @SerialName("include_system") val includeSystem: Boolean = false,
    @SerialName("include_self") val includeSelf: Boolean = true,
    @SerialName("include_keywords") val includeKeywords: List<String> = emptyList(),
    @SerialName("exclude_keywords") val excludeKeywords: List<String> = emptyList(),
    @SerialName("since_last") val sinceLast: Boolean = false,
)

@Serializable
internal data class Preview(
    @SerialName("message_count") val messageCount: Int,
    @SerialName("participant_count") val participantCount: Int,
    @SerialName("image_count") val imageCount: Int,
    @SerialName("start_time_ms") val startTimeMs: Long,
    @SerialName("end_time_ms") val endTimeMs: Long,
    @SerialName("estimated_tokens") val estimatedTokens: Long,
)

@Serializable
internal data class Row(
    val reference: String,
    @SerialName("message_id") val messageId: String,
    val sender: String,
    @SerialName("timestamp_ms") val timestampMs: Long,
    val scope: Scope,
    @SerialName("reply_to") val replyTo: String?,
    val text: String,
    @SerialName("image_count") val imageCount: Int,
)

@Serializable
internal data class Usage(
    @SerialName("input_tokens") val input: Long? = null,
    @SerialName("cached_input_tokens") val cached: Long? = null,
    @SerialName("output_tokens") val output: Long? = null,
    @SerialName("reasoning_tokens") val reasoning: Long? = null,
)

@Serializable
internal data class Report(
    val id: String,
    @SerialName("completed_ms") val completedMs: Long,
    @SerialName("profile_name") val profileName: String,
    val model: String,
    val text: String,
    val preview: Preview,
    val usage: Usage,
    val requests: Int,
    @SerialName("reused_chunks") val reusedChunks: Int,
    @SerialName("duration_ms") val durationMs: Long,
    val cost: Double?,
    val currency: String?,
    val snapshot: List<Row>?,
)

@Serializable
internal data class Completion(val text: String, val usage: Usage, val requests: Int)

@Serializable
internal data class Progress(
    val stage: String,
    val completed: Int = 0,
    val total: Int = 0,
    val text: String = "",
    val error: String? = null,
)

@Serializable
internal data class Options(
    val template: String,
    val instruction: String,
    @SerialName("skip_images") val skipImages: Boolean,
    @SerialName("save_snapshot") val saveSnapshot: Boolean,
    val concurrency: Int,
    val retry: Boolean,
    @SerialName("previous_report") val previousReport: String? = null,
)

@Serializable
internal data class Profile(
    val id: String = "",
    val name: String = "",
    val protocol: String = "openai_chat_completions",
    @SerialName("base_url") val baseUrl: String = "",
    val model: String = "",
    @SerialName("credential_ref") val credentialRef: String? = null,
    val vision: Boolean = false,
    val reasoning: Boolean = false,
    @SerialName("reasoning_effort") val reasoningEffort: String? = null,
    val stream: Boolean = false,
    @SerialName("context_window") val contextWindow: Int = 16384,
    @SerialName("max_output_tokens") val maxOutputTokens: Int? = null,
    @SerialName("timeout_seconds") val timeoutSeconds: Long = 180,
    @SerialName("allow_lan_http") val allowLanHttp: Boolean = false,
    val proxy: String? = null,
    val parameters: JsonObject = JsonObject(emptyMap()),
    @SerialName("extra_body") val extraBody: JsonObject = JsonObject(emptyMap()),
    val prices: Prices? = null,
) {
    val credentialId get() = credentialRef ?: id
}

@Serializable
internal data class Prices(
    val currency: String,
    val input: Double,
    @SerialName("cached_input") val cachedInput: Double?,
    val output: Double,
)

@Serializable
internal data class Credential(
    @SerialName("api_key") val key: String = "",
    val headers: Map<String, String> = emptyMap(),
)

@Serializable
internal data class ConversationDefaults(val modelId: String, val templateId: String)

@Serializable
internal data class Template(val id: String, val name: String, val body: String)

internal fun platformLabel(platform: String) = when (platform) {
    "qq" -> "QQ"
    "wechat" -> "微信"
    "mock" -> "模拟"
    else -> platform
}

@Serializable
internal data class AgentInput(
    val question: String,
    val timezone: String,
    val previous: JsonObject?,
    @SerialName("previous_question") val previousQuestion: String?,
    @SerialName("previous_answer") val previousAnswer: String?,
)

@Serializable
internal data class AgentReply(
    val text: String,
    val query: JsonObject?,
    val conversations: List<String>,
    val preview: Preview?,
    val rows: List<Row>,
)

internal data class AgentTurn(val question: String, val reply: AgentReply? = null, val error: String? = null)
