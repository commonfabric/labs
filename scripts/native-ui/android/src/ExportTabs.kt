/** App-owned Compose views over the Topics and reading list exports. */

package dev.commonfabric.ui

import java.io.File
import java.io.IOException

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

private val ink = Color(0xFF132F2E)
private val accent = Color(0xFF0E594F)
private val mist = Color(0xFFEFF7F4)

private fun JSONArray.records() = List(length()) { getJSONObject(it) }

private fun JSONObject.export(name: String): JSONObject =
    getJSONArray("exports").records().singleOrNull { it.getString("name") == name }
        ?: throw JSONException("Missing export")

private fun JSONObject.address(name: String) = export(name).getString("address")

private fun JSONObject.onlyField(): String {
    val fields = getJSONObject("fields")
    return fields.keys().asSequence().singleOrNull()
        ?: throw JSONException("Expected a single output field")
}

private data class Topic(val address: String, val number: Long, val title: String, val count: Int)
internal data class ThreadDetail(val address: String, val body: String, val replies: List<String>)

private fun topicSummary(row: JSONObject): Topic {
    val item = row.getJSONObject("fields")
    return Topic(item.getString("1"), item.getLong("5"), item.getString("6"), item.getInt("3"))
}

private fun JSONObject.text(first: String, continuation: String): String {
    val rest = getJSONArray(continuation)
    return buildString {
        append(getString(first))
        for (i in 0 until rest.length()) append(rest.getString(i))
    }
}

// Nested records have numeric field names in the compiled Topics interface.
internal fun detail(row: JSONObject): ThreadDetail {
    val result = row.getJSONObject("fields").getJSONObject(row.onlyField())
    val topic = result.getJSONArray("4").records().singleOrNull()
        ?: throw JSONException("Expected one topic")
    return ThreadDetail(
        topic.getString("0"),
        topic.getJSONObject("1").text("2", "3"),
        result.getJSONArray("2").records().map {
            val reply = it.getJSONObject("1")
            reply.getString("0") + "  ·  " + reply.text("3", "1")
        }
    )
}

private fun comment(topic: Topic, text: String): JSONObject {
    val row = JSONObject().put("0", "You (local)").put("1", JSONArray())
        .put("2", false).put("3", text).put("4", topic.address)
    return JSONObject().put("rows", JSONArray().put(row))
}

@Composable
internal fun heading(text: String) {
    BasicText(text, Modifier.semantics { heading() }, style = TextStyle(ink, 24.sp, FontWeight.Bold))
}

@Composable
internal fun button(title: String, enabled: Boolean = true, press: () -> Unit) {
    BasicText(
        title,
        modifier = Modifier.fillMaxWidth()
            .background(mist, RoundedCornerShape(12.dp))
            .clickable(enabled = enabled, role = Role.Button, onClick = press)
            .padding(16.dp),
        style = TextStyle(if (enabled) accent else Color.Gray, 16.sp, FontWeight.SemiBold)
    )
}

@Composable
internal fun authorInput(
    prompt: String,
    input: String,
    enabled: Boolean,
    singleLine: Boolean = false,
    onChange: (String) -> Unit,
) {
    BasicText(prompt, style = TextStyle(ink, 16.sp))
    BasicTextField(
        value = input,
        onValueChange = onChange,
        enabled = enabled,
        singleLine = singleLine,
        textStyle = TextStyle(ink, 17.sp),
        modifier = Modifier.fillMaxWidth()
            .semantics { contentDescription = prompt }
            .background(Color(0xFFF3F4F6), RoundedCornerShape(8.dp)).padding(16.dp)
    )
}

@Composable
private fun composer(
    prompt: String,
    label: String,
    data: FabricData,
    address: String,
    args: (String) -> JSONObject
) {
    val scope = rememberCoroutineScope()
    var input by remember { mutableStateOf("") }
    var waiting by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf("") }
    var pending by remember { mutableStateOf<String?>(null) }
    authorInput(prompt, input, !waiting && pending == null) { input = it }
    val event = pending
    val title = when {
        waiting -> "Working…"
        event != null -> "Check outcome"
        else -> label
    }
    button(title, !waiting && input.isNotBlank() && event != "") {
        if (!waiting) {
            waiting = true
            message = ""
            scope.launch {
                val outcome = if (event == null) {
                    data.call(address, args(input))
                } else {
                    data.outcome(address, event)
                }
                message = when (outcome.optString("status")) {
                    "committed", "withheld" -> {
                        pending = null
                        input = ""
                        "Saved"
                    }
                    "refused" -> {
                        pending = null
                        "Refused"
                    }
                    "fault" -> {
                        pending = null
                        "Failed"
                    }
                    "plan-changed" -> {
                        pending = null
                        "The app was updated. Nothing was saved."
                    }
                    "offline" -> {
                        pending = event
                        if (event == null) "Offline. Nothing was sent."
                        else "Offline. Check the outcome when reconnected."
                    }
                    else -> {
                        pending = outcome.optString("event", event ?: "")
                        "Outcome unknown. Check before resubmitting."
                    }
                }
                waiting = false
            }
        }
    }
    if (message.isNotEmpty()) BasicText(message)
}

@Composable
private fun unavailable(status: String) {
    BasicText(when (status) {
        "absent" -> "Opening…"
        "reconnecting" -> "Reconnecting…"
        else -> "View unavailable"
    })
}

@Composable
private fun books(data: FabricData, description: JSONObject) {
    val total by data.observe(remember {
        FabricQuery(description.address("count")) { row ->
            row.getJSONObject("fields").getInt(row.onlyField())
        }
    })
    var after by remember { mutableStateOf<String?>(null) }
    val items by data.observe(remember(after) {
        FabricQuery(description.address("items"), count = 50, after = after) { row ->
            row.getJSONObject("fields").getJSONObject(row.onlyField()).getString("0")
        }
    })
    if (total.status != "current") return unavailable(total.status)
    if (after != null) button("First books") { after = null }
    if (items.status != "current") return unavailable(items.status)
    heading("Reading list  ·  " + (total.rows.singleOrNull() ?: 0))
    composer("Book title", "Add to list", data, description.address("add")) {
        JSONObject().put("title", it)
    }
    for (title in items.rows) BasicText(title, style = TextStyle(ink, 18.sp))
    nextPage(items) { after = it }
}

@Composable
private fun nextPage(value: Observation<*>, advance: (String) -> Unit) {
    val frame = value.packet ?: return
    if (!frame.optBoolean("hasMore") || frame.isNull("after")) return
    val cursor = frame.getString("after")
    button("Next page") { advance(cursor) }
}

// The installer binds the compiled parameter so a stored thread opens offline.
internal fun topicRoutes(files: File, catalog: JSONObject): JSONObject {
    val routes = JSONObject(File(files, "topics-routes.json").readText())
    for (name in listOf("activity", "detail", "comment")) routes.getString(name)
    val parameters = catalog.getJSONObject("parameters").getJSONObject("topics")
        .getJSONArray("detail")
    if (parameters.length() != 1 || parameters.getString(0).isBlank()) {
        throw JSONException("Expected one detail parameter")
    }
    return routes.put("detailParameter", parameters.getString(0))
}

@Composable
private fun topics(data: FabricData, routes: JSONObject) {
    val route = routes.getString("activity")
    var after by remember { mutableStateOf<String?>(null) }
    val activity by data.observe(remember(after) {
        FabricQuery(route, count = 50, after = after, decode = ::topicSummary)
    })
    var selected by remember(after) { mutableStateOf<String?>(null) }
    if (after != null && selected == null) button("Latest topics") { after = null }
    val stored = activity.status == "stored"
    if (!stored && activity.status != "current") return unavailable(activity.status)
    if (stored) BasicText("Stored topics · read only")
    val topic = activity.rows.firstOrNull { it.address == selected }
    if (topic == null) {
        heading("Topics")
        for (item in activity.rows) {
            button("#${item.number}  ${item.title}  ·  ${item.count}") {
                selected = item.address
            }
        }
        nextPage(activity) { after = it }
        return
    }
    key(topic.address, topic.number) {
        BackHandler { selected = null }
        button("All topics") { selected = null }
        var start by remember { mutableStateOf(0) }
        val thread by data.observe(remember(start) {
            val parameter = routes.getString("detailParameter")
            val page = JSONObject().put("0", topic.number).put("1", start)
            FabricQuery(routes.getString("detail"), JSONObject().put(parameter, page), count = 1, decode = ::detail)
        })
        val detail = thread.rows.singleOrNull()
        if ((thread.status != "current" && thread.status != "stored") ||
            detail?.address != topic.address
        ) {
            unavailable(thread.status)
        } else {
            heading(topic.title)
            BasicText(detail.body, style = TextStyle(ink, 17.sp))
            if (!stored && thread.status == "current") {
                composer("Reply", "Send reply", data, routes.getString("comment")) {
                    comment(topic, it)
                }
            } else {
                BasicText("Stored discussion · read only")
            }
            if (start > 0) button("Earlier replies") { start = maxOf(0, start - 128) }
            for (reply in detail.replies) BasicText(reply, style = TextStyle(ink, 16.sp))
            if (detail.replies.size == 128 && start + 128 < topic.count) {
                button("Later replies") { start += 128 }
            }
        }
    }
}

@Composable
internal fun ExportTab(data: FabricData, files: File, tab: String) {
    val reading = tab == "books"
    val description by produceState<JSONObject?>(null, data, tab) {
        value = withContext(Dispatchers.IO) {
            try {
                val catalog = JSONObject(File(files, "catalog.json").readText())
                if (!reading) return@withContext topicRoutes(files, catalog)
                val instance = catalog.getJSONObject("sources").getString("reading")
                val desc = data.describe(instance) ?: return@withContext JSONObject()
                for (name in listOf("count", "items", "add")) desc.address(name)
                desc
            } catch (_: IOException) {
                JSONObject()
            } catch (_: JSONException) {
                JSONObject()
            }
        }
    }
    Column(
        Modifier.fillMaxWidth().imePadding()
            .verticalScroll(rememberScrollState()).padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        val desc = description
        when {
            desc == null -> unavailable("absent")
            desc.length() == 0 -> unavailable("withdrawn")
            !reading -> topics(data, desc)
            else -> books(data, desc)
        }
    }
}

// The provisioned address allows the first window to open before discovery.
@Composable
private fun activityRoute(files: File): String? {
    val route by produceState<String?>(null, files) {
        value = withContext(Dispatchers.IO) {
            try {
                JSONObject(File(files, "topics-routes.json").readText()).getString("activity")
            } catch (_: IOException) {
                ""
            } catch (_: JSONException) {
                ""
            }
        }
    }
    return route
}

/** A native observation above the browser, both owned by the same lease. */
@Composable
internal fun LatestTopic(data: FabricData, files: File) {
    val activity = activityRoute(files) ?: return unavailable("absent")
    if (activity.isBlank()) return unavailable("withdrawn")
    val latest by data.observe(remember(activity) {
        FabricQuery(activity, count = 1, decode = ::topicSummary)
    })
    val label = when (latest.status) {
        "current" -> "Latest"
        "stored" -> "Stored"
        else -> return unavailable(latest.status)
    }
    val topic = latest.rows.firstOrNull() ?: return
    BasicText(
        "$label · #${topic.number} ${topic.title} · ${topic.count} replies",
        Modifier.fillMaxWidth().background(mist).padding(12.dp),
        style = TextStyle(accent, 15.sp, FontWeight.SemiBold),
        maxLines = 2
    )
}
