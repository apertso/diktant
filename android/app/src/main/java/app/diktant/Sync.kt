package app.diktant

import android.accounts.Account
import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.InputType
import android.util.Log
import android.view.View
import android.widget.EditText
import android.widget.Toast
import android.widget.TextView
import com.google.android.gms.auth.api.identity.AuthorizationRequest
import com.google.android.gms.auth.api.identity.AuthorizationResult
import com.google.android.gms.auth.api.identity.ClearTokenRequest
import com.google.android.gms.auth.api.identity.Identity
import com.google.android.gms.common.api.ApiException
import com.google.android.gms.common.api.CommonStatusCodes
import com.google.android.gms.common.api.Scope
import java.util.concurrent.Executors
import uniffi.diktant_core.CoreException
import uniffi.diktant_core.GoogleAccount
import uniffi.diktant_core.GoogleLink
import uniffi.diktant_core.LinkPrompt
import uniffi.diktant_core.GoogleUpdate
import uniffi.diktant_core.SyncData
import uniffi.diktant_core.googleEmail
import uniffi.diktant_core.googleSyncToken

/**
 * Google Drive sync, shared with the desktop apps. Google Play services holds
 * the Google session. The core encrypts, merges and uploads. Main thread only,
 * except for the core calls on [worker].
 */
internal object Sync {
    const val SIGN_IN = 81
    private const val STALE = 10 * 60_000L
    private val worker = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())
    private val scopes = listOf(Scope("https://www.googleapis.com/auth/drive.appdata"))
    private var account: GoogleAccount? = null
    private var link: GoogleLink? = null
    private var prompt: LinkPrompt? = null
    private var conflict: Pair<SyncData, GoogleUpdate>? = null
    private var busy = false
    private var reconnect = false
    private var last = 0L
    private var note = ""
    private var render: (() -> Unit)? = null
    val waiting get() = conflict != null
    val reviewing get() = link != null && account == null
    /** Synced values replaced local ones. */
    var applied: (() -> Unit)? = null
    /** The sync state shown in Settings changed. */
    var changed: (() -> Unit)? = null

    private fun update(message: String, working: Boolean = false) {
        note = message
        busy = working
        render?.invoke()
        changed?.invoke()
    }

    private fun client(context: Context) = Identity.getAuthorizationClient(context.applicationContext)

    private fun signIn(activity: Activity) {
        if (busy) return
        update("Opening Google sign-in…", true)
        val request = AuthorizationRequest.builder().setRequestedScopes(scopes).apply {
            val saved = Recognition(activity).session
            if (saved != null) setAccount(Account(googleEmail(saved), "com.google"))
            else setPrompt(AuthorizationRequest.Prompt.SELECT_ACCOUNT)
        }.build()
        client(activity).authorize(request).addOnSuccessListener { result ->
            val intent = result.pendingIntent
            if (!result.hasResolution() || intent == null) connect(activity.applicationContext, result)
            else runCatching { activity.startIntentSenderForResult(intent.intentSender, SIGN_IN, null, 0, 0, 0) }
                .onFailure { update("Couldn’t open Google sign-in.") }
        }.addOnFailureListener(::signInFailed)
    }

    fun signedIn(context: Context, data: Intent?) {
        try { connect(context.applicationContext, client(context).getAuthorizationResultFromIntent(data)) }
        catch (e: ApiException) { signInFailed(e) }
    }

    private fun signInFailed(e: Exception) {
        val code = (e as? ApiException)?.statusCode
        Log.w("Diktant", "Google authorization failed: $code ${e.message}")
        update(when {
            code == CommonStatusCodes.DEVELOPER_ERROR || e.message.orEmpty().contains("console", true) ->
                "Google sign-in isn’t set up for this build."
            code == CommonStatusCodes.CANCELED -> "Sign-in cancelled."
            code == CommonStatusCodes.NETWORK_ERROR -> "Can’t connect to Google. Try again."
            else -> "Google sign-in failed. Check Google Play services and try again."
        })
    }

    private fun connect(app: Context, result: AuthorizationResult) {
        val token = result.accessToken ?: return update("Allow Diktant to use its private Google Drive folder.")
        update("Looking for your synced settings…", true)
        worker.execute {
            val found = runCatching { GoogleAccount.fromToken(token) }
            main.post {
                account = found.getOrNull()
                busy = false
                if (account == null) update(found.exceptionOrNull()!!.reason) else start(app)
            }
        }
    }

    private fun start(app: Context) {
        val google = account ?: return
        if (busy) return
        val saved = Recognition(app).session
        if (saved != null) {
            account = null
            // Play services owns the token. Check it belongs to the saved account.
            try { google.reconnect(saved) } catch (e: Exception) { return update(e.reason) }
            reconnect = false
            run(app)
        } else if (google.existing()) {
            update("Requesting device approval…", true)
            linkWork(app) { google.request() }
        } else {
            val state = try { google.create() } catch (e: Exception) { return update(e.reason) }
            if (!Recognition(app).saveSession(state)) return update("Couldn’t save the sync key on this phone.")
            account = null
            run(app)
        }
    }

    private fun showLink(app: Context, request: GoogleLink) {
        val view = request.prompt()
        if (view.closed) {
            clearLink()
            update(view.message)
            return
        }
        link = request
        prompt = view
        update(view.message)
        schedule(app)
    }

    private val pollToken = Any()
    private fun schedule(app: Context) {
        main.removeCallbacksAndMessages(pollToken)
        if (render != null && link != null) main.postDelayed({
            if (!busy) advance(app, false) else schedule(app)
        }, pollToken, 2500L)
    }

    private fun clearLink() {
        main.removeCallbacksAndMessages(pollToken)
        link = null
        prompt = null
    }

    private fun cancelLink() {
        val current = link ?: return
        clearLink()
        worker.execute { runCatching { current.cancel() } }
    }

    private fun linkWork(app: Context, block: () -> GoogleLink) {
        busy = true
        worker.execute {
            val result = runCatching(block)
            main.post {
                result.onSuccess { showLink(app, it) }.onFailure {
                    clearLink()
                    update(it.reason)
                }
            }
        }
    }

    private fun advance(app: Context, confirm: Boolean) {
        if (busy) return
        val current = link ?: return
        val view = prompt ?: return
        if (current.expired()) {
            clearLink()
            return update("Device request expired.")
        }
        if (view.finish && confirm) return join(app) { current.finish(it) }
        if (confirm == view.poll) return schedule(app)
        if (confirm) update(view.message, true)
        linkWork(app) { current.advance(confirm); current }
    }

    /** Quiet unless signed in. [stale] skips a sync that ran recently. */
    fun run(context: Context, stale: Boolean = false) {
        val app = context.applicationContext
        if (busy || conflict != null || reconnect) return
        if (link?.expired() == true) { clearLink(); update("Device request expired.") }
        if (link != null && prompt?.review != true) return
        if (stale && last != 0L && SystemClock.elapsedRealtime() - last < STALE) return
        val settings = Recognition(app)
        val state = settings.session ?: return
        val (local, email) = try { settings.syncData(state) to googleEmail(state) }
            catch (e: Exception) { return update(e.reason) }
        last = SystemClock.elapsedRealtime()
        if (link != null) clearLink()
        update("Syncing with Google Drive…", true)
        val request = AuthorizationRequest.builder().setRequestedScopes(scopes)
            .setAccount(Account(email, "com.google")).build()
        client(app).authorize(request).addOnSuccessListener { result ->
            val token = result.accessToken
            if (result.hasResolution() || token == null) {
                reconnect = true
                update("Reconnect to Google to resume sync on this phone.")
            } else perform(app, local, token) { googleSyncToken(state, token, local) }
        }.addOnFailureListener { update("Can’t connect to Google. Try again.") }
    }

    private fun join(app: Context, operation: (SyncData) -> GoogleUpdate) {
        if (busy) return
        val local = try { Recognition(app).syncData(null) } catch (e: Exception) { return update(e.reason) }
        // Joining must not switch every computer to this phone's choices.
        clearLink()
        perform(app, local, null) { operation(local.copy(useAzure = true, editor = "raw", checkUpdates = true)) }
    }

    private fun perform(app: Context, before: SyncData, token: String?, block: () -> GoogleUpdate) {
        update("Syncing with Google Drive…", true)
        worker.execute {
            val result = runCatching(block)
            main.post {
                val change = result.getOrNull()
                if (change == null) {
                    // Play services caches tokens. Drop this one in case Google rejected it.
                    token?.let { client(app).clearToken(ClearTokenRequest.builder().setToken(it).build()) }
                    val error = result.exceptionOrNull()!!
                    if (token != null && error is CoreException.GoogleAuth) reconnect = true
                    update(error.reason)
                } else if (change.alternative != null) {
                    conflict = before to change
                    update("Both this phone and another device changed: ${change.conflicts}.")
                } else save(app, before, change, change.data)
            }
        }
    }

    private fun save(app: Context, before: SyncData, change: GoogleUpdate, data: SyncData) {
        val settings = Recognition(app)
        val session = settings.session
        val now = runCatching { settings.syncData(session) }.getOrNull()
        if (now != before) {
            // Never overwrite a setting saved during the request.
            update("Settings changed on this phone. Sync again.")
            return run(app)
        }
        if (!settings.applySync(data, change.state)) return update("Couldn’t save synced settings on this phone.")
        account = null
        val request = change.request
        if (request != null) {
            showLink(app, request)
            if (render == null) Toast.makeText(app, "Review a new device in Google Drive sync", Toast.LENGTH_LONG).show()
        } else update("Settings synced. Changes sync automatically.")
        if (data != before) applied?.invoke()
        if (change.alternative != null) run(app)
    }

    private fun signOut(context: Context) {
        if (busy) return
        cancelLink()
        val left = Recognition(context).signOut()
        if (left) { account = null; conflict = null; reconnect = false; last = 0L }
        update(if (left) "Your settings and the encrypted Drive copy are kept."
            else "Couldn’t remove the Google session from this phone.")
    }

    private fun recovery(activity: Activity) {
        val google = account ?: return
        if (prompt?.legacy != true) {
            AlertDialog.Builder(activity).setTitle("Lost all trusted devices?")
                .setMessage("Without a trusted device, the encrypted copy cannot be recovered. To start over, delete Diktant’s hidden app data in Google Drive on a computer under Settings → Manage apps, then sign in again. This permanently deletes the synced copy. Local settings stay on each device.")
                .setPositiveButton("OK", null).show()
            return
        }
        val pass = EditText(activity).apply {
            hint = "Previous sync passphrase"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            setSingleLine()
            isSaveEnabled = false
            importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
        }
        main.removeCallbacksAndMessages(pollToken)
        AlertDialog.Builder(activity).setTitle("Recover synced settings")
            .setMessage("Use your old sync passphrase for ${google.email()}.")
            .setView(pass)
            .setPositiveButton("Recover") { _, _ ->
                val text = pass.text.toString()
                cancelLink()
                join(activity.applicationContext) { google.recover(text, it) }
            }
            .setNegativeButton("Cancel", null).show()
            .setOnDismissListener { pass.text.clear(); schedule(activity.applicationContext) }
    }

    private fun review(activity: Activity) {
        val (before, change) = conflict ?: return
        val mine = change.alternative ?: return
        fun choose(data: SyncData) {
            conflict = null
            save(activity.applicationContext, before, change, data)
        }
        AlertDialog.Builder(activity).setTitle("Choose which changes to keep")
            .setMessage("Conflicting changes: ${change.conflicts}. Other changes will be merged.")
            .setPositiveButton("Use Drive copy") { _, _ -> choose(change.data) }
            .setNeutralButton("Use this phone") { _, _ -> choose(mine) }
            .setNegativeButton("Cancel", null).show()
    }

    fun show(activity: Activity) {
        val status = TextView(activity).apply {
            textSize = 16f
            setPadding(activity.dp(24), activity.dp(12), activity.dp(24), 0)
        }
        val dialog = AlertDialog.Builder(activity).setTitle("Google Drive sync").setView(status)
            .setPositiveButton("Sync", null).setNeutralButton("Sign out", null)
            .setNegativeButton("Close", null).show()
        val primary = dialog.getButton(AlertDialog.BUTTON_POSITIVE)
        val exit = dialog.getButton(AlertDialog.BUTTON_NEUTRAL)
        val app = activity.applicationContext
        val draw = {
            val settings = Recognition(activity)
            val state = settings.session
            val email = account?.email() ?: state?.let { runCatching { googleEmail(it) }.getOrNull() }
            status.text = listOf(email.orEmpty(), note.ifEmpty {
                "Share your API keys, recognition and cleanup choices, and dictionary with Diktant on your computers. They are encrypted before upload. Dictations are never synced."
            }).filter { it.isNotEmpty() }.joinToString("\n\n")
            val view = prompt
            primary.text = when {
                view != null -> view.button.ifEmpty { "No device?" }
                conflict != null -> "Review changes"
                reconnect -> "Reconnect"
                state != null -> "Sync now"
                account != null -> "Try again"
                else -> "Sign in with Google"
            }
            primary.visibility = if (reviewing && view?.poll == true) View.GONE else View.VISIBLE
            primary.isEnabled = !busy
            exit.text = when {
                reviewing -> "Decline"
                state != null -> "Sign out"
                else -> "Cancel"
            }
            exit.visibility = if (state != null || account != null) View.VISIBLE else View.GONE
            exit.isEnabled = !busy
        }
        primary.setOnClickListener {
            when {
                busy -> return@setOnClickListener
                prompt?.poll == true -> recovery(activity)
                link != null -> advance(app, true)
                conflict != null -> review(activity)
                reconnect -> signIn(activity)
                Recognition(activity).session != null -> run(activity)
                account != null -> start(app)
                else -> signIn(activity)
            }
        }
        exit.setOnClickListener {
            if (busy) return@setOnClickListener
            when {
                reviewing -> { cancelLink(); update("Device request declined.") }
                account != null -> signOut(app)
                else -> AlertDialog.Builder(activity).setTitle("Sign out of sync?")
                    .setMessage("This removes the sync key from this phone. Make sure another device can approve you before signing out. Your local settings stay here.")
                    .setPositiveButton("Sign out") { _, _ -> signOut(app) }
                    .setNegativeButton("Cancel", null).show()
            }
        }
        render = draw
        dialog.setOnDismissListener {
            if (render === draw) { render = null; main.removeCallbacksAndMessages(pollToken) }
        }
        if (link != null) schedule(app) else if (account == null) run(app)
        draw()
    }
}
