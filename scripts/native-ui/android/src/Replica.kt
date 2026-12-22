/** Private Android storage for the optional native replica. */

package dev.commonfabric.ui

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import android.util.Log
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.viewModelScope
import java.io.File
import java.security.KeyStore
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.function.Consumer
import javax.crypto.BadPaddingException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

internal suspend fun sessionCleanup(withdraw: () -> Unit, erase: suspend () -> Unit): String? {
    val failures = mutableListOf<String>()
    try {
        withdraw()
    } catch (_: Exception) {
        failures.add("widget snapshot")
    }
    try {
        erase()
    } catch (error: Exception) {
        if (error is kotlinx.coroutines.CancellationException) throw error
        failures.add("local copy")
    }
    if (failures.isEmpty()) return null
    return "Could not remove the " + failures.joinToString(" and ") + ". Retry closing the session."
}

// Storage operations belong to the task. A recreated activity must wait
// for the same operation before it can start another reader and publisher.
internal class StorageChange : ViewModel() {
    private var pending: Job? = null
    private var closed = false
    var closingSlot = ""
        private set
    var closing by mutableStateOf(false)
        private set
    var busy by mutableStateOf(false)
        private set
    var status by mutableStateOf("")
        private set

    fun run(activity: Panel, session: Session, close: Boolean, work: () -> String) {
        if (busy || closed || (closing && !close) || !activity.owns(session)) return
        if (close) closingSlot = session.storageSlot
        closing = close
        busy = true
        pending = viewModelScope.launch {
            try {
                if (close) {
                    val problem = sessionCleanup({ activity.withdraw(session) }) {
                        withContext(Dispatchers.IO) { work() }
                    }
                    status = problem ?: "Session closed."
                    closed = problem == null
                    if (closed && !activity.isDestroyed) activity.finishAndRemoveTask()
                } else {
                    status = withContext(Dispatchers.IO) { work() }
                }
            } catch (error: Exception) {
                if (error is kotlinx.coroutines.CancellationException) throw error
                status = "Could not update local storage."
            } finally {
                busy = false
            }
        }
    }

    suspend fun canOpen(activity: ComponentActivity): Boolean {
        pending?.join()
        if (closed) activity.finishAndRemoveTask()
        return !closed
    }

    fun release(session: Session) {
        val task = pending
        if (task == null) session.close()
        else task.invokeOnCompletion { session.close() }
    }
}

internal object Replica {
    internal class MissingWrappingKey : Exception()

    private const val prefix = "dev.commonfabric.ui.replica.v1."
    private const val provider = "AndroidKeyStore"
    private const val algorithm = "AES/GCM/NoPadding"

    // Opt in separately for each provisioned credential and deployment.
    // The native host further partitions rows by the effective reader.
    private fun slot(context: Context): String {
        val settings = JSONObject(File(context.filesDir, "session.json").readText())
        val scope = listOf("CF_DEPLOYMENT", "CF_KEY_FILE").joinToString("\u0000") {
            settings.getString(it)
        }
        return MessageDigest.getInstance("SHA-256").digest(scope.encodeToByteArray())
            .joinToString("") { "%02x".format(it) }
    }

    private fun sealed(context: Context, slot: String) =
        AtomicFile(File(context.noBackupFilesDir, prefix + slot))

    private fun keys() = KeyStore.getInstance(provider).apply { load(null) }

    // Keep the wrapping key inside Android Keystore. Only the native host
    // receives the per-installation secret, through a private byte buffer.
    @Synchronized
    private fun enable(context: Context, slot: String) {
        val file = sealed(context, slot)
        if (file.baseFile.exists()) return
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, provider)
        generator.init(
            KeyGenParameterSpec.Builder(
                prefix + slot, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
            ).setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        )
        val cipher = Cipher.getInstance(algorithm)
        cipher.init(Cipher.ENCRYPT_MODE, generator.generateKey())
        check(cipher.iv.size == 12)
        val secret = ByteArray(32)
        val bytes = try {
            SecureRandom().nextBytes(secret)
            cipher.iv + cipher.doFinal(secret)
        } finally {
            secret.fill(0)
        }
        val stream = file.startWrite()
        try {
            stream.write(bytes)
            file.finishWrite(stream)
        } catch (error: Exception) {
            file.failWrite(stream)
            throw error
        }
    }

    private fun secret(context: Context, slot: String): ByteArray {
        val bytes = sealed(context, slot).readFully()
        if (bytes.size != 12 + 32 + 16) throw BadPaddingException()
        val key = keys().getKey(prefix + slot, null) as? SecretKey ?: throw MissingWrappingKey()
        val cipher = Cipher.getInstance(algorithm)
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, bytes, 0, 12))
        return cipher.doFinal(bytes, 12, bytes.size - 12)
    }

    // Decryption can fail permanently after OS key invalidation or damage to
    // the wrapped file. Transient storage errors must leave a retry possible.
    internal fun recover(read: () -> ByteArray): ByteArray? = try {
        read()
    } catch (error: Exception) {
        if (error !is BadPaddingException && error !is KeyPermanentlyInvalidatedException &&
            error !is MissingWrappingKey
        ) throw error
        null
    }

    private fun removeKey(context: Context, slot: String) {
        keys().deleteEntry(prefix + slot)
        val file = sealed(context, slot)
        file.delete()
        check(!file.baseFile.exists())
    }

    @Synchronized
    internal fun forget(context: Context, session: Session) {
        if (session.attached) {
            check(session.forgetReplica())
        } else if (sealed(context, session.storageSlot).baseFile.exists()) {
            val bytes = recover { secret(context, session.storageSlot) }
            if (bytes == null) {
                Log.w("Fabric", "The local key is unavailable. Encrypted files may remain.")
            } else {
                try {
                    check(Session.eraseLocal(context.filesDir.path, bytes))
                } finally {
                    bytes.fill(0)
                }
            }
        }
        // A previous attempt may have removed the wrapping key but failed
        // to delete the file. Retrying that deletion needs no decryption.
        removeKey(context, session.storageSlot)
    }

    @Synchronized
    private fun start(context: Context): Pair<Session, Boolean> {
        val path = context.filesDir.path
        val slot = try {
            slot(context)
        } catch (_: Exception) {
            return Session(path, "", null) to true
        }
        if (!sealed(context, slot).baseFile.exists()) return Session(path, slot, null) to false
        val bytes = try {
            recover { secret(context, slot) }
        } catch (_: Exception) {
            return Session(path, slot, null) to true
        }
        if (bytes == null) {
            Log.w("Fabric", "The local key is unavailable. Encrypted files may remain.")
            runCatching { removeKey(context, slot) }
            return Session(path, slot, null) to true
        }
        return try {
            val session = Session(path, slot, bytes)
            if (session.available()) session to false else Session(path, slot, null) to true
        } finally {
            bytes.fill(0)
        }
    }

    private fun change(activity: ComponentActivity) =
        ViewModelProvider(activity)[StorageChange::class.java]

    @JvmStatic
    fun closing(activity: Panel) = change(activity).closing

    @JvmStatic
    fun release(activity: Panel, session: Session) = change(activity).release(session)

    @JvmStatic
    fun open(activity: ComponentActivity, ready: Consumer<Session>): Job =
        activity.lifecycleScope.launch {
            val state = change(activity)
            if (!state.canOpen(activity)) return@launch
            if (state.closing) {
                ready.accept(Session(state.closingSlot))
                return@launch
            }
            var pending: Session? = null
            try {
                val (session, unavailable) = withContext(Dispatchers.IO) {
                    start(activity).also { pending = it.first }
                }
                if (unavailable) {
                    Toast.makeText(activity, "Local storage unavailable", Toast.LENGTH_LONG).show()
                }
                ready.accept(session)
                pending = null
            } finally {
                pending?.close()
            }
        }

    @Composable
    fun Settings(activity: Panel, session: Session) {
        val slot = session.storageSlot
        if (slot.isEmpty() || (!session.available() && !closing(activity))) {
            BasicText("Connect to the demo before changing storage settings.")
            return
        }
        val state = change(activity)
        val context = activity.applicationContext
        val enabled = sealed(context, slot).baseFile.exists()
        Column(
            modifier = Modifier.imePadding().verticalScroll(rememberScrollState()).padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp)
        ) {
            heading("Private storage on this device")
            BasicText(
                if (enabled) "Remove the local key and any replica the app can open."
                else "Allow the app to retain eligible data here when the deployment permits it."
            )
            button(
                if (enabled) "Remove local storage" else "Allow local storage",
                !state.busy && !state.closing
            ) {
                state.run(activity, session, close = false) {
                    if (enabled) {
                        forget(context, session)
                        if (session.attached) "Local storage removed."
                        else "Local key removed. Unopened encrypted files may remain."
                    } else {
                        enable(context, slot)
                        "Storage will be requested on the next app start."
                    }
                }
            }
            button("Close session and forget local copy", !state.busy) {
                state.run(activity, session, close = true) {
                    if (session.attached || sealed(context, slot).baseFile.exists()) {
                        forget(context, session)
                    }
                    "Session closed."
                }
            }
            if (state.status.isNotEmpty()) BasicText(state.status)
            if (session.attached && enabled && !state.closing && !state.busy) {
                key(session) { OfflineRequests(activity.filesDir, session) }
            }
        }
    }
}

// No snapshot yet means loading. A snapshot with no list means withdrawal.
private data class QueueSnapshot(val items: List<QueuedCall>?)

@Composable
private fun OfflineRequests(files: File, session: Session) {
    val data = remember { FabricData(session) }
    val owner = LocalLifecycleOwner.current
    val snapshot by produceState<QueueSnapshot?>(null, data, owner) {
        owner.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            value = null
            try {
                data.queuedCalls().collect { value = QueueSnapshot(it) }
            } catch (cancelled: kotlinx.coroutines.CancellationException) {
                value = null
                throw cancelled
            }
        }
    }
    heading("Offline requests")
    val items = snapshot?.items
    when {
        snapshot == null -> BasicText("Loading offline requests…")
        items == null -> BasicText("Offline requests unavailable")
        // The draft and the action scope expire with the reader's list.
        else -> RequestForm(files, data, items)
    }
}

@Composable
private fun RequestForm(files: File, data: FabricData, items: List<QueuedCall>) {
    val scope = rememberCoroutineScope()
    var title by remember { mutableStateOf("") }
    var message by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    val ready = !busy
    suspend fun address() = withContext(Dispatchers.IO) {
        JSONObject(File(files, "catalog.json").readText()).getString("readingAdd")
    }
    fun perform(action: suspend () -> String) {
        if (busy) return
        busy = true
        message = "Working…"
        scope.launch {
            try {
                message = action()
            } catch (error: Exception) {
                if (error is kotlinx.coroutines.CancellationException) throw error
                message = "Request unavailable. Check the list before retrying."
            } finally {
                busy = false
            }
        }
    }

    BasicText("Prepare while connected. Queued titles send automatically when online.")
    button("Prepare offline additions", ready) {
        perform {
            if (data.prepare(address())) "Ready for offline additions."
            else "Connect to prepare offline additions."
        }
    }
    authorInput("Book title", title, ready, singleLine = true) { title = it }
    button("Queue title", ready && title.isNotBlank()) {
        val text = title
        perform {
            if (data.queue(address(), JSONObject().put("title", text)) != null) {
                title = ""
                "Title queued."
            } else "Could not queue title. Check storage and prepare again."
        }
    }
    if (message.isNotEmpty()) BasicText(message)
    BasicText("Pending and unsuccessful")
    when {
        items.isEmpty() -> BasicText("No outstanding requests")
        else -> items.forEach { item ->
            key(item.event) {
                val name = item.address.substringAfterLast('/').ifEmpty { "Request" }
                val status = if (item.status == "possibly-lost") "Some queued requests may have been lost."
                else item.status
                BasicText("$name · ${item.event.take(8)} · $status")
                item.dependency?.let { BasicText("Depends on ${it.take(8)}") }
                if (item.dismissible) button("Dismiss", ready) {
                    perform {
                        if (data.dismissQueued(item)) "Request dismissed."
                        else "Could not dismiss request."
                    }
                }
            }
        }
    }
}
