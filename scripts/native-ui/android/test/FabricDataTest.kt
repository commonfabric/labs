package dev.commonfabric.ui

import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.json.JSONException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.assertThrows
import org.junit.Test

class FabricDataTest {
    @Test
    fun localRequestsWithdrawAndDismissOnlyTheSelectedFailure() = runBlocking {
        val id = "ab".repeat(32)
        val first = """{"event":"$id","status":"waiting","address":"reading/add"}"""
        val last = """{"event":"$id","status":"refused","address":"reading/add","dependency":"parent"}"""
        val snapshot = """{"status":"current","calls":[$last]}"""
        val data = FabricData { request ->
            val input = JSONObject(request)
            when (input.getString("op")) {
                "follow-queued" -> flowOf(
                    """{"status":"current","calls":[$first]}""", snapshot,
                    """{"status":"withdrawn"}""", snapshot
                )
                "dismiss" -> {
                    assertEquals(id, input.getString("event"))
                    assertEquals(2, input.length())
                    flowOf("""{"status":"dismissed"}""")
                }
                else -> error("Unexpected request")
            }
        }
        val changes = data.queuedCalls().toList()
        assertEquals(3, changes.size)
        assertTrue(!data.dismissQueued(changes[0]!!.single()))
        val failure = changes[1]!!.single()
        assertEquals("parent", failure.dependency)
        assertTrue(data.dismissQueued(failure))
        assertTrue(changes.last() == null)
        for (end in listOf(emptyFlow<String>(), flowOf("{"), flowOf(snapshot))) {
            assertTrue(FabricData { end }.queuedCalls().toList().last() == null)
        }
    }

    @Test
    fun onlyPermanentKeyLossCanSkipLocalErasure() {
        val bytes = byteArrayOf(1)
        assertTrue(Replica.recover { bytes } === bytes)
        assertTrue(Replica.recover { throw javax.crypto.BadPaddingException() } == null)
        assertTrue(Replica.recover { throw Replica.MissingWrappingKey() } == null)
        assertThrows(java.security.UnrecoverableKeyException::class.java) {
            Replica.recover {
                throw java.security.UnrecoverableKeyException().apply {
                    initCause(java.io.IOException())
                }
            }
        }
        assertThrows(java.io.IOException::class.java) {
            Replica.recover { throw java.io.IOException() }
        }
    }

    @Test
    fun closingAttemptsBothRemovalsAndReportsEachFailure() = runBlocking {
        for (widget in listOf(false, true)) {
            for (replica in listOf(false, true)) {
                var attempted = 0
                val message = sessionCleanup({
                    attempted++
                    check(!widget)
                }) {
                    attempted++
                    check(!replica)
                }
                assertEquals(2, attempted)
                assertEquals(!widget && !replica, message == null)
                assertEquals(widget, message?.contains("widget snapshot") == true)
                assertEquals(replica, message?.contains("local copy") == true)
            }
        }
    }

    @Test
    fun typedRowsRetainTheirLabelsAndWithdrawOnDisconnect() = runBlocking {
        val args = JSONObject().put("page", 7)
        val query = FabricQuery("activity", args, count = 3, projection = listOf(5)) {
            it.getJSONObject("fields").getInt("5")
        }
        args.put("page", 12)
        val client = FabricData { encoded ->
            val request = JSONObject(encoded)
            assertEquals("follow", request.getString("op"))
            assertEquals(3, request.getInt("count"))
            assertEquals(7, request.getJSONObject("args").getInt("page"))
            assertEquals(5, request.getJSONArray("projection").getInt(0))
            flowOf(
                """{"status":"current","rows":[{"fields":{"5":7},"labels":{"5":[1]}}]}"""
            )
        }
        val deliveries = client.follow(query).toList()
        assertEquals(listOf(7), deliveries.first().rows)
        val row = deliveries.first().packet!!.getJSONArray("rows").getJSONObject(0)
        assertEquals(1, row.getJSONObject("labels").getJSONArray("5").getInt(0))
        assertEquals("withdrawn", deliveries.last().status)
        assertTrue(deliveries.last().rows.isEmpty())
    }

    @Test
    fun aReconnectClearsLiveRowsBeforeStoredAndFreshBaselines() = runBlocking {
        val client = FabricData {
            flowOf(
                """{"status":"current","rows":[{"id":1}]}""",
                """{"status":"reconnecting"}""",
                """{"status":"stored","rows":[{"id":2}]}""",
                """{"status":"current","rows":[{"id":3}]}"""
            )
        }
        val deliveries = client.follow(FabricQuery("items") { it.getInt("id") }).toList()
        assertEquals(
            listOf("current", "reconnecting", "stored", "current", "withdrawn"),
            deliveries.map { it.status }
        )
        assertEquals(
            listOf(listOf(1), emptyList(), listOf(2), listOf(3), emptyList()),
            deliveries.map { it.rows }
        )
    }

    @Test
    fun aMissingReceiptDoesNotConfirmAnInvocation() = runBlocking {
        val client = FabricData { emptyFlow() }
        assertEquals("uncertain", client.call("add", JSONObject()).getString("status"))
        assertEquals("withdrawn", client.read(FabricQuery("items") { it }).status)
    }

    @Test
    fun anUncertainOutcomeIsCheckedWithoutSubmittingAgain() = runBlocking {
        val calls = mutableListOf<String>()
        val client = FabricData { encoded ->
            val request = JSONObject(encoded)
            calls.add(request.getString("op"))
            if (calls.size == 1) {
                flowOf("""{"status":"uncertain","event":"123"}""")
            } else {
                assertEquals("123", request.getJSONObject("args").getString("event"))
                flowOf("""{"status":"withheld","event":"123"}""")
            }
        }
        val receipt = client.call("add", JSONObject())
        val result = client.outcome("add", receipt.getString("event"))
        assertEquals("withheld", result.getString("status"))
        assertEquals(listOf("call", "outcome"), calls)
    }

    @Test
    fun threadDetailRetainsArticleIdentityAndRequiresExactlyOneArticle() {
        val row = JSONObject("""{"fields":{"8":{"2":[],"4":[
            {"0":"article","1":{"2":"One","3":[" two"]}}
        ]}}}""")
        val article = detail(row)
        assertEquals("article", article.address)
        assertEquals("One two", article.body)
        val entries = row.getJSONObject("fields").getJSONObject("8").getJSONArray("4")
        entries.put(entries.getJSONObject(0))
        assertThrows(JSONException::class.java) { detail(row) }
    }
}
