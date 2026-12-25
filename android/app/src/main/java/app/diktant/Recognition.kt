package app.diktant

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import org.json.JSONObject
import uniffi.diktant_core.AzureCredential
import uniffi.diktant_core.SyncData
import uniffi.diktant_core.googlePhoneData

private const val SESSION = "google-sync"
private const val GROQ = "groq-key"

/** Speech, cleanup and dictionary settings shared by the recorder and floating mic. */
internal class Recognition(context: Context) {
    /** The on-phone cleanup model. */
    val local = java.io.File(context.filesDir, Engine.MURMUR)
    private val prefs = context.getSharedPreferences("speech", Context.MODE_PRIVATE)
    private val alias = "Diktant.Azure"
    private val resource get() = prefs.getString("resource", "").orEmpty()
    private val enabled get() = prefs.getBoolean("azure", true)
    val configured get() = enabled && resource.isNotEmpty() && prefs.contains("key")

    private fun wrappingKey(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(alias, null) as? SecretKey)?.let { return it }
        val spec = KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            .apply { init(spec) }.generateKey()
    }

    private fun encrypt(name: String, key: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, wrappingKey())
        cipher.updateAAD(name.toByteArray())
        check(cipher.iv.size == 12)
        return Base64.encodeToString(cipher.iv + cipher.doFinal(key.toByteArray()), Base64.NO_WRAP)
    }

    private fun decrypt(name: String, value: String): String? = runCatching {
        val data = Base64.decode(value, Base64.NO_WRAP)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, wrappingKey(), GCMParameterSpec(128, data, 0, 12))
        cipher.updateAAD(name.toByteArray())
        cipher.doFinal(data, 12, data.size - 12).decodeToString()
    }.getOrNull()

    // Snapshot the account at Start. Android Keystore can unlock the key in
    // parallel with opening the microphone, without caching it between takes.
    private fun savedKey(): () -> Pair<String, String>? {
        val name = resource
        val encrypted = prefs.getString("key", null)
        return { encrypted?.let { decrypt(name, it) }?.let { name to it } }
    }

    fun prepareCredentials() = Engine.cloud.submit<Pair<String, String>?>(savedKey())

    /** Whole-word replacements applied after editing. */
    var dictionary: Map<String, String>
        get() {
            val json = JSONObject(prefs.getString("dictionary", null) ?: return emptyMap())
            return json.keys().asSequence().associateWith(json::getString)
        }
        set(value) = prefs.edit().putString("dictionary", JSONObject(value).toString()).apply()

    // Device-local like Windows. Sync only selects cloud versus offline.
    var cohere get() = prefs.getBoolean("cohere", false)
        set(value) = prefs.edit().putBoolean("cohere", value).apply()
    var sounds get() = prefs.getBoolean("sounds", true)
        set(value) = prefs.edit().putBoolean("sounds", value).apply()
    val offlineName get() = if (cohere) "Cohere Nano" else "GigaAM"

    var azure get() = enabled
        set(value) = prefs.edit().putBoolean("azure", value).apply()
    val azureResource get() = if (prefs.contains("key")) resource else ""

    fun saveAzure(name: String, key: String) = runCatching {
        prefs.edit().putString("resource", name).putString("key", encrypt(name, key)).commit()
    }.getOrDefault(false)

    fun removeAzure() = prefs.edit().remove("key").remove("resource").putBoolean("azure", false).apply()

    /** "raw", "groq" or "ollama". "ollama" means local: Ollama on a computer, Polish on the phone. */
    var editor: String
        get() = prefs.getString("editor", "raw").orEmpty()
        set(value) { adopt(); prefs.edit().putString("editor", value).apply() }
    val groqKey get() = prefs.getString("groq", null)?.let { decrypt(GROQ, it) }
    /** The editor to run after recognition. Empty when it is off or its model is not downloaded. */
    val cleanup get() = when (val choice = editor) {
        "groq" -> choice
        "ollama" -> if (Engine.local && local.isFile) choice else ""
        else -> ""
    }

    fun saveGroq(key: String): Boolean {
        adopt()
        return runCatching { prefs.edit().putString("groq", encrypt(GROQ, key)).commit() }.getOrDefault(false)
    }

    fun removeGroq() { adopt(); prefs.edit().remove("groq").apply() }

    var checkUpdates get() = prefs.getBoolean("updates", true)
        set(value) { adopt(); prefs.edit().putBoolean("updates", value).apply() }

    // The first phone sync carried these values without storing them here. Take
    // them over before the first local edit, so none of them looks removed.
    private fun adopt() {
        if (prefs.contains("editor")) return
        val edit = prefs.edit().putString("editor", "raw")
        session?.let { state ->
            val data = googlePhoneData(state, null, true, emptyMap())
            edit.putString("editor", data.editor).putBoolean("updates", data.checkUpdates)
            data.groq?.let { edit.putString("groq", encrypt(GROQ, it)) }
        }
        edit.commit()
    }

    /** Google sync state. It contains the sync key, so it is stored encrypted. */
    val session get() = prefs.getString("sync", null)?.let { decrypt(SESSION, it) }

    fun saveSession(state: String) = runCatching {
        prefs.edit().putString("sync", encrypt(SESSION, state)).commit()
    }.getOrDefault(false)

    fun signOut() = prefs.edit().remove("sync").commit()

    fun syncData(state: String?): SyncData {
        val azure = savedKey().invoke()?.let { (name, key) -> AzureCredential(name, key) }
        // An unreadable key must not look like a deleted key to other devices.
        check(azure != null || !prefs.contains("key")) { "Couldn’t read the saved Azure key. Enter it again." }
        val data = googlePhoneData(state, azure, enabled, dictionary)
        if (!prefs.contains("editor")) return data
        val groq = groqKey
        check(groq != null || !prefs.contains("groq")) { "Couldn’t read the saved Groq key. Enter it again." }
        return data.copy(groq = groq, editor = editor, checkUpdates = checkUpdates)
    }

    /** One commit, so settings and the sync state never disagree. */
    fun applySync(data: SyncData, state: String) = runCatching {
        val edit = prefs.edit().putBoolean("azure", data.useAzure).putString("sync", encrypt(SESSION, state))
            .putString("dictionary", JSONObject(data.dictionary).toString())
            .putString("editor", data.editor).putBoolean("updates", data.checkUpdates)
        val azure = data.azure
        if (azure == null) edit.remove("key").remove("resource")
        else edit.putString("resource", azure.resource).putString("key", encrypt(azure.resource, azure.key))
        val groq = data.groq
        if (groq == null) edit.remove("groq") else edit.putString("groq", encrypt(GROQ, groq))
        edit.commit()
    }.getOrDefault(false)
}
