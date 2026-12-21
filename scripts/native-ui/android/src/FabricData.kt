/** Typed observations of labeled exports on the application's native session. */

package dev.commonfabric.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.key
import androidx.compose.runtime.produceState
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.buffer
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.singleOrNull
import kotlinx.coroutines.flow.takeWhile
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/** A query captures the argument values at construction. */
internal class FabricQuery<T>(
    address: String,
    args: JSONObject = JSONObject(),
    count: Int? = null,
    after: String? = null,
    projection: List<Int>? = null,
    val decode: (JSONObject) -> T,
) {
    private val input = JSONObject()
        .put("address", address)
        .put("args", args)
        .put("count", count)
        .put("after", after)
        .put("projection", projection?.let { JSONArray(it) })
        .toString()

    fun request(operation: String): JSONObject = JSONObject(input).put("op", operation)
}

/** The wire packet carries the ordered edits, labels and reference metadata. */
internal class Observation<T>(
    val status: String,
    val rows: List<T> = emptyList(),
    val packet: JSONObject? = null,
)

internal data class QueuedCall(
    val event: String,
    val address: String,
    val status: String,
    val dependency: String?,
) {
    val dismissible get() = status != "waiting" && status != "uncertain"
}

/** A trusted application can describe, follow and invoke named exports. */
internal class FabricData(private val exchange: (String) -> Flow<String>) {
    constructor(session: Session) : this({ request ->
        observations<Session.Feed, String> { emit ->
            session.Feed(request, emit)
        }.map { (_, frame) -> frame }
    })

    private suspend fun once(input: JSONObject): JSONObject? =
        exchange(input.toString()).map { JSONObject(it) }
            .flowOn(Dispatchers.IO).singleOrNull()

    suspend fun describe(address: String): JSONObject? =
        once(JSONObject().put("op", "describe").put("address", address))

    suspend fun call(address: String, args: JSONObject): JSONObject =
        once(JSONObject().put("op", "call").put("address", address).put("args", args))
            ?: JSONObject().put("status", "uncertain")

    suspend fun outcome(address: String, event: String): JSONObject =
        once(JSONObject().put("op", "outcome").put("address", address)
            .put("args", JSONObject().put("event", event)))
            ?: JSONObject().put("status", "uncertain").put("event", event)

    suspend fun prepare(address: String): Boolean =
        once(JSONObject().put("op", "prepare").put("address", address))
            ?.optString("status") == "prepared"

    suspend fun queue(address: String, args: JSONObject): String? =
        once(JSONObject().put("op", "queue").put("address", address).put("args", args))
            ?.takeIf { it.optString("status") == "waiting" }?.getString("event")

    suspend fun dismissQueued(item: QueuedCall): Boolean =
        item.dismissible && once(JSONObject().put("op", "dismiss").put("event", item.event))
            ?.optString("status") == "dismissed"

    /** Null withdraws the list. A missing item does not establish an outcome. */
    fun queuedCalls(): Flow<List<QueuedCall>?> = flow<List<QueuedCall>?> {
        exchange(JSONObject().put("op", "follow-queued").toString())
            .map { JSONObject(it) }
            .takeWhile { it.getString("status") == "current" }
            .collect { frame ->
                val calls = frame.getJSONArray("calls")
                emit(List(calls.length()) { index ->
                    val item = calls.getJSONObject(index)
                    QueuedCall(
                        item.getString("event"), item.getString("address"),
                        item.getString("status"),
                        if (item.isNull("dependency")) null else item.getString("dependency")
                    )
                })
            }
        emit(null)
    }.catch { failure ->
        if (failure !is JSONException) throw failure
        emit(null)
    }.flowOn(Dispatchers.IO).buffer(0)

    private fun <T> query(
        operation: String,
        query: FabricQuery<T>,
    ): Flow<Observation<T>> = flow {
        val input = query.request(operation)
        var active = true
        exchange(input.toString()).collect { encoded ->
            val frame = JSONObject(encoded)
            val status = frame.getString("status")
            active = status == "current" || status == "stored"
            val rows = if (active) {
                val source = frame.getJSONArray("rows")
                List(source.length()) { query.decode(source.getJSONObject(it)) }
            } else emptyList()
            emit(Observation(status, rows, frame))
        }
        if (active && operation == "follow") emit(Observation("withdrawn"))
    }.catch { failure ->
        if (failure !is JSONException) throw failure
        emit(Observation("withdrawn"))
    }.flowOn(Dispatchers.IO).buffer(0)

    suspend fun <T> read(query: FabricQuery<T>): Observation<T> =
        query("read", query).singleOrNull() ?: Observation("withdrawn")

    fun <T> follow(query: FabricQuery<T>): Flow<Observation<T>> =
        query("follow", query)

    /** Remember the query while its inputs are unchanged. */
    @Composable
    fun <T> observe(query: FabricQuery<T>): State<Observation<T>> {
        val owner = LocalLifecycleOwner.current
        return key(this, owner, query) {
            produceState(Observation<T>("absent")) {
                owner.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
                    try {
                        follow(query).collect { value = it }
                    } catch (cancelled: CancellationException) {
                        value = Observation("absent")
                        throw cancelled
                    }
                }
            }
        }
    }
}
