package com.guzhengsvt.chatanalyzer

import android.content.Context
import java.io.File
import java.io.InputStream
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

internal class NativeChatFile(
    val platform: String,
    val path: String,
    val identity: String,
    val modifiedMs: Long,
    val size: Long,
)

internal class NativeChatFiles(private val context: Context) {
    fun list(): List<NativeChatFile> {
        val command = context.assets.open("list_native_sources.sh").bufferedReader().use { it.readText() }
        return readRoot("/system/bin/sh -s", command) { input ->
            input.bufferedReader().lineSequence().mapNotNull { line ->
                val fields = line.split(' ')
                if (fields.size != 5) return@mapNotNull null
                val (platform, path, identity, modified, length) = fields
                val candidate = when (platform) {
                    "qq" -> qqPath.matches(path) && qqUid.matches(identity)
                    "wechat" -> wechatPath.matches(path) && identity.toIntOrNull() != null
                    else -> false
                }
                if (!candidate) return@mapNotNull null
                val size = length.toLongOrNull() ?: return@mapNotNull null
                val seconds = modified.toLongOrNull() ?: return@mapNotNull null
                NativeChatFile(platform, path, identity, seconds * 1000, size)
            }.sortedByDescending { it.modifiedMs }.toList()
        }
    }

    suspend fun copySnapshot(source: NativeChatFile, target: File) {
        copySnapshotPath(source.path, target)
        if (source.platform == "qq") {
            for (name in listOf("group_info.db", "profile_info.db")) {
                val path = source.path.substringBeforeLast('/') + "/" + name
                if (readRoot("if [ -f '$path' ]; then echo yes; fi") { it.bufferedReader().readLine() } != "yes") continue
                val companion = File(target.parentFile, name)
                try {
                    copySnapshotPath(path, companion)
                } catch (failure: CancellationException) { throw failure }
                catch (_: Exception) {
                    companion.delete()
                    File(companion.path + "-wal").delete()
                }
            }
        }
    }

    private suspend fun copySnapshotPath(path: String, target: File) {
        val wal = File(target.path + "-wal")
        val quote = "'$path'"
        val stat = "stat -c '%i:%s:%y:%z' $quote; if [ -f $quote-wal ]; then stat -c '%i:%s:%y:%z' $quote-wal; fi"
        repeat(3) {
            currentCoroutineContext().ensureActive()
            val before = readRoot(stat) { it.bufferedReader().readLines() }
            check(before.isNotEmpty()) { "找不到选定的原库" }
            val dbBytes = sizeOf(before[0])
            val logBytes = before.getOrNull(1)?.let(::sizeOf) ?: 0
            if (!copy("cat $quote", target, dbBytes)) return@repeat
            if (logBytes > 0) {
                if (!copy("cat $quote-wal", wal, logBytes)) return@repeat
            } else {
                wal.delete()
            }
            val after = readRoot(stat) { it.bufferedReader().readLines() }
            if (before == after) return
        }
        error("聊天应用正在写入原库，请稍后再读")
    }

    private fun sizeOf(stat: String): Long = stat.split(':', limit = 3).getOrNull(1)?.toLongOrNull()
        ?: error("无法确认原库文件大小")

    private suspend fun copy(command: String, target: File, size: Long): Boolean {
        check(size in 0..512L * 1024 * 1024) { "原库或 WAL 超过 512 MiB" }
        val process = root(command)
        try {
            var remaining = size
            val complete = process.inputStream.use { input ->
                target.outputStream().use { output ->
                    val buffer = ByteArray(64 * 1024)
                    while (remaining > 0) {
                        currentCoroutineContext().ensureActive()
                        val count = input.read(buffer, 0, minOf(remaining, buffer.size.toLong()).toInt())
                        if (count < 0) break
                        output.write(buffer, 0, count)
                        remaining -= count
                    }
                    remaining == 0L && input.read() == -1
                }
            }
            return complete && process.waitFor() == 0
        } finally {
            process.destroy()
        }
    }

    private fun <T> readRoot(command: String, script: String? = null, read: (InputStream) -> T): T {
        val process = root(command)
        try {
            process.outputStream.use { output -> script?.let { output.write(it.toByteArray()) } }
            val value = process.inputStream.use(read)
            when (process.waitFor()) {
                0 -> return value
                41 -> error("设备 Root 配置没有 QQ 和微信私有目录的读取权限")
                else -> error("请在设备的 Root 管理器中授权 Chat Analyzer")
            }
        } finally {
            process.destroy()
        }
    }

    private fun root(command: String): Process = try {
        // The app's Android mount namespace hides the other private app directories.
        ProcessBuilder("su", "--mount-master", "-c", command).redirectError(File("/dev/null")).start()
    } catch (_: java.io.IOException) {
        error("设备的 Root 管理器尚未向 Chat Analyzer 提供 su")
    }

    private companion object {
        val qqPath = Regex("/data/user/0/com\\.tencent\\.mobileqq/databases/nt_db/nt_qq_[0-9a-f]{32}/nt_msg\\.db")
        val qqUid = Regex("u_[a-zA-Z0-9_-]{22}")
        val wechatPath = Regex("/data/user/0/com\\.tencent\\.mm/MicroMsg/[0-9a-f]{32}/EnMicroMsg\\.db")
    }
}
