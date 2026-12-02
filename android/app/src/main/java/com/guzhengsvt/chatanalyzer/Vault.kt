package com.guzhengsvt.chatanalyzer

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import java.io.File
import java.nio.ByteBuffer
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal class Vault(context: Context) {
    private val directory = File(context.noBackupFilesDir, "model-credentials").apply { mkdirs() }

    private fun file(id: String): AtomicFile {
        require(id.matches(Regex("[A-Za-z0-9-]{1,100}"))) { "凭证索引无效" }
        return AtomicFile(File(directory, id))
    }

    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
            init(
                KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .build()
            )
            generateKey()
        }
    }

    @Synchronized
    fun read(id: String): Credential {
        val file = file(id)
        if (!file.baseFile.exists()) return Credential()
        val buffer = ByteBuffer.wrap(file.readFully())
        val ivSize = buffer.get().toInt()
        require(ivSize == 12 && buffer.remaining() > ivSize) { "模型凭证无法读取" }
        val iv = ByteArray(ivSize).also(buffer::get)
        val ciphertext = ByteArray(buffer.remaining()).also(buffer::get)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, iv))
        cipher.updateAAD(id.encodeToByteArray())
        val plaintext = cipher.doFinal(ciphertext)
        return try { codec.decodeFromString<Credential>(plaintext.decodeToString()) }
        finally { plaintext.fill(0) }
    }

    @Synchronized
    fun write(id: String, credential: Credential) {
        if (credential.key.isEmpty() && credential.headers.isEmpty()) {
            file(id).delete()
            return
        }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key())
        cipher.updateAAD(id.encodeToByteArray())
        val plaintext = codec.encodeToString(credential).encodeToByteArray()
        val ciphertext = try { cipher.doFinal(plaintext) } finally { plaintext.fill(0) }
        val file = file(id)
        val output = file.startWrite()
        try {
            output.write(cipher.iv.size)
            output.write(cipher.iv)
            output.write(ciphertext)
            file.finishWrite(output)
        } catch (error: Exception) {
            file.failWrite(output)
            throw error
        }
    }

    fun delete(id: String) = file(id).delete()

    @Synchronized
    fun retain(ids: Set<String>) {
        directory.listFiles()?.forEach { file ->
            if (file.name.substringBefore('.') !in ids) file.delete()
        }
    }

    private companion object {
        const val ALIAS = "chat-analyzer-credential-v1"
    }
}
