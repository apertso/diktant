package app.diktant

import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.text.InputType
import android.util.Base64
import android.view.View
import android.widget.*
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import uniffi.diktant_core.azureResourceName

/** Per-device recognition settings shared by the recorder and floating mic. */
internal class Recognition(context: Context) {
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

    fun credentials(): Pair<String, String>? {
        if (!configured) return null
        return runCatching {
            val name = resource
            val data = Base64.decode(prefs.getString("key", ""), Base64.NO_WRAP)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, wrappingKey(), GCMParameterSpec(128, data, 0, 12))
            cipher.updateAAD(name.toByteArray())
            name to cipher.doFinal(data, 12, data.size - 12).decodeToString()
        }.getOrNull()
    }

    fun show(activity: Activity, changed: () -> Unit) {
        val engines = Spinner(activity).apply {
            adapter = ArrayAdapter(activity, android.R.layout.simple_spinner_dropdown_item,
                listOf("Azure MAI 2.5 Clean (cloud)", "GigaAM v4 (on device)"))
            setSelection(if (enabled) 0 else 1)
        }
        val name = EditText(activity).apply {
            hint = "Azure resource or project URL"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            setSingleLine()
            setText(resource)
        }
        val secret = EditText(activity).apply {
            hint = if (prefs.contains("key")) "Replace saved Azure key" else "Azure API key"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            setSingleLine()
            isSaveEnabled = false
            importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
        }
        val form = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            val margin = (20 * resources.displayMetrics.density).toInt()
            setPadding(margin, margin / 2, margin, 0)
            addView(engines)
            addView(TextView(activity).apply {
                text = "Azure sends audio to Microsoft after Stop, including from the floating mic. Charges may apply. Without a key or connection, Diktant uses GigaAM on this phone."
            })
            addView(name)
            addView(secret)
        }
        val dialog = AlertDialog.Builder(activity).setTitle("Speech recognition")
            .setView(ScrollView(activity).apply { addView(form) })
            .setPositiveButton("Save", null).setNegativeButton("Cancel", null)
            .apply {
                if (prefs.contains("key")) setNeutralButton("Remove key") { _, _ ->
                    prefs.edit().remove("key").remove("resource").putBoolean("azure", false).apply()
                    changed()
                }
            }.show()
        dialog.setOnDismissListener { secret.text.clear() }
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
            val key = secret.text.toString().trim()
            val input = name.text.toString().trim()
            val edit = prefs.edit().putBoolean("azure", engines.selectedItemPosition == 0)
            if (key.isNotEmpty() || input != resource) {
                val label = azureResourceName(input)
                if (label.isBlank()) {
                    name.error = "Enter an Azure resource name or Foundry project URL"
                    return@setOnClickListener
                }
                if (key.isEmpty() || key.any { it.code !in 33..126 }) {
                    secret.error = "Enter the API key for this resource"
                    return@setOnClickListener
                }
                val encrypted = runCatching { encrypt(label, key) }.getOrNull()
                if (encrypted == null) {
                    secret.error = "Couldn’t save the key on this device"
                    return@setOnClickListener
                }
                edit.putString("resource", label).putString("key", encrypted)
            }
            edit.apply()
            dialog.dismiss()
            changed()
        }
    }
}
