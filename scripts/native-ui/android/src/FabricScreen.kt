/** Lifecycle-bound subscriptions and the Android presentation chooser. */

package dev.commonfabric.ui

import android.widget.ScrollView
import java.util.function.Consumer

import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.trySendBlocking
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.launch
import org.json.JSONObject

/**
 * A collection owns the native reader until cancellation or EOF. The
 * reader delivers on its own thread and waits for each value to be taken.
 */
internal fun <Handle : AutoCloseable, T : Any> observations(
    open: ((T?) -> Unit) -> Handle,
): Flow<Pair<Handle, T>> = flow {
    val frames = Channel<T>(Channel.RENDEZVOUS)
    val handle = open { frame ->
        if (frame == null) frames.close() else frames.trySendBlocking(frame)
    }
    try {
        for (frame in frames) emit(handle to frame)
    } finally {
        frames.cancel()
        handle.close()
    }
}

/** Binds the host's own surface declaration to the captured action token. */
internal fun sendConfirmation(
    node: JSONObject,
    implementedUI: String,
    send: (String) -> Boolean,
): Boolean {
    if (node.optString("kind") != "trusted-android-button" ||
        implementedUI.isBlank() || implementedUI != node.optString("reviewSurface") ||
        node.optString("reviewAction").isBlank() || node.optString("action").isBlank()
    ) return false
    return send(
        JSONObject().put("action", node.getString("action"))
            .put("value", node.getLong("value"))
            .put("text", "")
            .put("implementedUI", implementedUI)
            .toString()
    )
}

/** Owns the current surface for the activity's visible lifetime. */
internal class FabricScreen(
    private val activity: Panel,
    scroll: ScrollView,
    choose: Consumer<String>,
) {
    private val selected = MutableStateFlow<Pair<String, Session?>>("topics" to null)
    private var web: WebPanel? = null
    private var reader: Job? = null
    private var surface: Session.Surface? = null

    init {
        activity.setContent {
            val selection by selected.collectAsStateWithLifecycle()
            val (app, owner) = selection
            Column(
                Modifier.fillMaxSize().background(Color.White).safeDrawingPadding()
            ) {
                Row(
                    Modifier.fillMaxWidth().horizontalScroll(rememberScrollState())
                        .selectableGroup().padding(12.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    for ((id, title) in listOf(
                        "topics" to "Topics",
                        "studio" to "Studio light",
                        "data" to "Data",
                        "books" to "Books",
                        "web" to "Web",
                        "storage" to "Storage"
                    )) {
                        val active = app == id
                        BasicText(
                            title,
                            modifier = Modifier
                                .background(
                                    if (active) Color(0xFF0E594F) else Color(0xFFEFF7F4),
                                    RoundedCornerShape(12.dp)
                                )
                                .selectable(active, role = Role.Tab) { choose.accept(id) }
                                .padding(horizontal = 12.dp, vertical = 14.dp),
                            style = TextStyle(
                                color = if (active) Color.White else Color(0xFF0E594F),
                                fontWeight = FontWeight.SemiBold,
                                fontSize = 16.sp
                            )
                        )
                    }
                }
                if (owner != null && app == "web") {
                    key(owner) {
                        AndroidView(
                            factory = { WebPanel(activity, owner).also { web = it } },
                            onRelease = { it.close() },
                            modifier = Modifier.fillMaxSize()
                        )
                    }
                } else if (owner != null && app == "storage") {
                    key(owner) { Replica.Settings(activity, owner) }
                } else if (owner != null) {
                    key(owner, app) {
                        ExportTab(remember { FabricData(owner) }, activity.filesDir, app)
                    }
                } else {
                    AndroidView(
                        factory = { scroll },
                        onRelease = { (it.parent as? android.view.ViewGroup)?.removeView(it) },
                        modifier = Modifier.fillMaxSize()
                    )
                }
            }
        }
    }

    fun observe(
        owner: Session,
        app: String,
        focus: Long,
        draw: Consumer<String?>,
    ) {
        stop()
        val nativeTab = app in setOf("data", "books", "web", "storage")
        selected.value = app to if (nativeTab) owner else null
        if (nativeTab) return
        reader = activity.lifecycleScope.launch {
            observations<Session.Surface, String> { receive ->
                owner.Surface(app, "android", focus, receive)
            }.collect { (handle, frame) ->
                surface = handle
                draw.accept(frame)
            }
            surface = null
            draw.accept(null)
        }
    }

    fun send(event: String): Boolean = surface?.send(event) == true

    fun confirm(node: JSONObject, implementedUI: String): Boolean =
        sendConfirmation(node, implementedUI, ::send)

    fun stop() {
        web?.close()
        web = null
        selected.value = selected.value.first to null
        reader?.cancel()
        reader = null
        surface = null
    }
}
