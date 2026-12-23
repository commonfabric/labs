package dev.commonfabric.ui

import java.security.MessageDigest
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.assertThrows
import org.junit.Test

class FabricScreenTest {
    @Test
    fun widgetRequiresASnapshotFromThePastHour() {
        val now = 8_000_000L
        assertTrue(Widget.current(now, now))
        assertTrue(Widget.current(now - 3_599_999L, now))
        assertFalse(Widget.current(now - 3_600_000L, now))
        assertFalse(Widget.current(now + 1, now))
        assertFalse(Widget.current(Long.MIN_VALUE, now))
    }

    @Test
    fun cancellationReleasesTheReaderAndDiscardsLateDelivery() = runBlocking {
        lateinit var emit: (Int?) -> Unit
        var closed = 0
        val stream = observations<AutoCloseable, Int> { callback ->
            emit = callback
            AutoCloseable { closed++ }
        }
        val received = mutableListOf<Int>()
        val job = launch(start = CoroutineStart.UNDISPATCHED) {
            stream.collect { received.add(it.second) }
        }
        job.cancelAndJoin()
        assertEquals(1, closed)
        emit(1)
        assertTrue(received.isEmpty())
    }

    @Test
    fun theLastFrameArrivesBeforeClose() = runBlocking {
        lateinit var emit: (String?) -> Unit
        var closed = 0
        val stream = observations<AutoCloseable, String> { callback ->
            emit = callback
            AutoCloseable { closed++ }
        }
        val received = mutableListOf<String>()
        val job = launch(start = CoroutineStart.UNDISPATCHED) {
            stream.map { it.second }.toList(received)
        }
        withContext(Dispatchers.IO) {
            emit("first")
            emit("withdrawn")
            emit(null)
        }
        job.join()
        assertEquals(listOf("first", "withdrawn"), received)
        assertEquals(1, closed)
    }

    @Test
    fun onlyTheMatchingSurfaceCanConfirmAnActiveControl() {
        val node = JSONObject()
            .put("kind", "trusted-android-button")
            .put("reviewSurface", "LockLight")
            .put("reviewAction", "Lock")
            .put("action", "token")
            .put("value", 0)
        val sent = mutableListOf<String>()
        assertFalse(sendConfirmation(node, "Other", sent::add))
        assertTrue(sendConfirmation(node, "LockLight", sent::add))
        node.put("action", "")
        assertFalse(sendConfirmation(node, "LockLight", sent::add))
        val event = JSONObject(sent.single())
        assertEquals("LockLight", event.getString("implementedUI"))
        assertEquals("token", event.getString("action"))
    }

    @Test
    fun verifiesTheCompiledAssetBeforeAddingAPerDocumentNonce() {
        val bytes = "script-src 'sha256-pin'; style-src 'unsafe-inline'".encodeToByteArray()
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
            .joinToString("") { "%02x".format(it) }
        val page = verifiedDocument(bytes, digest)
        assertTrue(page.startsWith("script-src 'sha256-pin' 'nonce-"))
        assertTrue(page.endsWith("'; style-src 'unsafe-inline'"))
        assertFalse(page == verifiedDocument(bytes, digest))
        assertThrows(IllegalArgumentException::class.java) {
            verifiedDocument(bytes + 0, digest)
        }
    }
}
