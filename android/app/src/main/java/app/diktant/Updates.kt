package app.diktant

import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.Uri
import android.provider.Settings
import java.io.File
import uniffi.diktant_core.CancelToken
import uniffi.diktant_core.ProgressListener
import uniffi.diktant_core.UpdateInfo
import uniffi.diktant_core.checkForUpdate
import uniffi.diktant_core.downloadUpdate
import uniffi.diktant_core.downloadVerified
import uniffi.diktant_core.prepareModels

internal fun Context.metered() = getSystemService(ConnectivityManager::class.java).isActiveNetworkMetered

/** Readable text for core errors. */
internal val Throwable.reason: String get() = when (this) {
    is uniffi.diktant_core.CoreException.Failed -> this.reason
    is uniffi.diktant_core.CoreException.GoogleAuth -> "Google access expired. Reconnect to resume sync."
    is uniffi.diktant_core.CoreException.Cancelled -> "Cancelled"
    else -> message ?: "Unknown error"
}

internal fun mb(bytes: Long) = "%.0f MB".format(bytes / 1e6)

internal fun progress(block: (Long, Long) -> Unit) = object : ProgressListener {
    private var last = 0L
    override fun onProgress(done: ULong, total: ULong) {
        val now = System.nanoTime()
        if (now - last > 250_000_000L || done == total) { last = now; block(done.toLong(), total.toLong()) }
    }
}

/** Speech model and optional Polish model downloads, resumable and verified by the core. */
internal object Downloads {
    @Volatile var active: CancelToken? = null

    fun speech(dir: File, cohere: Boolean, report: (Long, Long) -> Unit) {
        val token = CancelToken().also { active = it }
        try {
            if (cohere) uniffi.diktant_core.prepareCohere(dir.path, progress(report), token)
            else prepareModels(dir.path, emptyList(), progress(report), token)
        } finally { active = null }
    }

    // Pinned like android/device.py. Offered on the first Polish request only.
    private const val MURMUR_URL = "https://huggingface.co/satoshiNakomoroReal/murmur-cleanup/resolve/4568426cc5992d3a4b2b307f7f4760db45ac1d52/" + Engine.MURMUR
    const val MURMUR_BYTES = 1_049_614_912L
    private const val MURMUR_SHA256 = "2d3ffe87ee0a50b2cb7ea1087d16f2a02bfd106841b8ec96047812134ade9d52"

    fun murmur(dir: File, report: (Long, Long) -> Unit) {
        val token = CancelToken().also { active = it }
        try {
            downloadVerified(MURMUR_URL, File(dir, Engine.MURMUR).path, MURMUR_BYTES.toULong(), MURMUR_SHA256, progress(report), token)
        } finally { active = null }
    }
}

/**
 * Signed update discovery and one-tap install. The core verifies the signed
 * metadata, size and SHA-256; Android verifies the package signer matches the
 * installed app and asks the user to confirm.
 */
internal class Updates(private val activity: Activity, private val status: (String) -> Unit, private val busy: () -> Boolean) {
    private val action = "app.diktant.UPDATE_STATUS"
    private var file: File? = null
    private val prefs = activity.getSharedPreferences("updates", Context.MODE_PRIVATE)
    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
                PackageInstaller.STATUS_PENDING_USER_ACTION ->
                    intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)?.let {
                        activity.startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    }
                PackageInstaller.STATUS_SUCCESS -> status("Updated")
                else -> status("Update not installed. This version keeps working.")
            }
        }
    }

    init { activity.registerReceiver(receiver, IntentFilter(action), Context.RECEIVER_NOT_EXPORTED) }

    fun close() = runCatching { activity.unregisterReceiver(receiver) }

    fun check(manual: Boolean = false) = Thread {
        val found = runCatching { checkForUpdate("android") }
        activity.runOnUiThread {
            if (activity.isDestroyed) return@runOnUiThread
            val u = found.getOrNull()
            when {
                u == null -> if (manual) status(found.exceptionOrNull()?.reason ?: "Diktant is up to date")
                !manual && prefs.getLong("skipped", 0) >= u.build.toLong() -> {}
                else -> offer(u)
            }
        }
    }.start()

    private fun offer(u: UpdateInfo) {
        android.app.AlertDialog.Builder(activity)
            .setTitle("Diktant ${u.version} is available")
            .setMessage(u.notes.ifBlank { "Bug fixes and improvements." } + "\n\nDownload size: ${mb(u.size.toLong())}" +
                (if (activity.metered()) "\nYou are on a metered connection." else "") +
                "\n\nModels, settings and the floating mic stay as they are.")
            .setPositiveButton("Update") { _, _ -> download(u) }
            .setNegativeButton("Later") { _, _ -> prefs.edit().putLong("skipped", u.build.toLong()).apply() }
            .show()
    }

    private fun download(u: UpdateInfo) {
        val dest = File(activity.cacheDir, "updates/diktant-${u.version}-${u.build}.apk")
        dest.parentFile?.mkdirs()
        status("Downloading update…")
        Thread {
            val r = runCatching {
                downloadUpdate(u, dest.path, progress { d, t -> activity.runOnUiThread { status("Downloading update · ${d * 100 / maxOf(t, 1)}%") } }, CancelToken())
            }
            activity.runOnUiThread {
                if (r.isFailure) { status("Update failed · ${r.exceptionOrNull()?.reason}. This version keeps working."); return@runOnUiThread }
                file = dest
                installWhenIdle()
            }
        }.start()
    }

    /** Never interrupt a recording or a Polish request. */
    fun installWhenIdle() {
        val apk = file ?: return
        if (busy()) { status("Update ready. Installs after this dictation."); return }
        if (!sameSigner(apk)) { apk.delete(); file = null; status("Update rejected: signer does not match."); return }
        if (!activity.packageManager.canRequestPackageInstalls()) {
            status("Allow Diktant to install updates, then tap Update again.")
            activity.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${activity.packageName}")))
            return
        }
        file = null
        val installer = activity.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setAppPackageName(activity.packageName)
        val id = installer.createSession(params)
        installer.openSession(id).use { s ->
            s.openWrite("base.apk", 0, apk.length()).use { out -> apk.inputStream().use { it.copyTo(out) }; s.fsync(out) }
            val intent = Intent(action).setPackage(activity.packageName)
            val pending = PendingIntent.getBroadcast(activity, id, intent, PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            s.commit(pending.intentSender)
        }
        status("Confirm the update")
    }

    private fun sameSigner(apk: File): Boolean {
        val pm = activity.packageManager
        val flags = PackageManager.GET_SIGNING_CERTIFICATES
        val archive = pm.getPackageArchiveInfo(apk.path, flags) ?: return false
        val mine = pm.getPackageInfo(activity.packageName, flags)
        if (archive.packageName != activity.packageName || archive.longVersionCode <= mine.longVersionCode) return false
        val a = archive.signingInfo?.apkContentsSigners?.map { it.toCharsString() }?.toSet() ?: return false
        val b = mine.signingInfo?.apkContentsSigners?.map { it.toCharsString() }?.toSet() ?: return false
        return a.isNotEmpty() && a == b
    }
}
