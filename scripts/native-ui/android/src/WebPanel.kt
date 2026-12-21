/** The embedded renderer owns one private port and one native mount. */

package dev.commonfabric.ui

import android.app.AlertDialog
import android.content.DialogInterface
import android.net.Uri
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebMessage
import android.webkit.WebMessagePort
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import androidx.activity.ComponentActivity
import androidx.compose.ui.platform.ComposeView
import androidx.lifecycle.lifecycleScope
import java.io.File
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONException
import org.json.JSONObject

internal fun verifiedDocument(bytes: ByteArray, expected: String): String {
    val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
    require(digest.joinToString("") { "%02x".format(it) } == expected)
    val nonce = Base64.getEncoder().encodeToString(ByteArray(18).also(SecureRandom()::nextBytes))
    val page = bytes.decodeToString()
    require("; style-src" in page)
    return page.replaceFirst("; style-src", " 'nonce-$nonce'; style-src")
}

internal class WebPanel(
    private val activity: ComponentActivity,
    private val session: Session,
) : LinearLayout(activity), AutoCloseable {
    private val split = Button(activity)
    private val mounts = LinearLayout(activity)
    private var name = "topics"
    private var second: RenderPage? = null

    init {
        orientation = VERTICAL
        mounts.orientation = VERTICAL
        val tabs = LinearLayout(activity)
        addView(tabs)
        addView(mounts, LayoutParams(LayoutParams.MATCH_PARENT, 0, 1f))
        for ((source, title) in listOf(
            "topics" to "Topics",
            "studio" to "Studio light",
            "bulletin" to "Bulletin",
        )) {
            tabs.addView(Button(activity).apply {
                text = title
                isAllCaps = false
                setOnClickListener { open(source) }
            }, LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f))
        }
        tabs.addView(split, LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f))
        split.isAllCaps = false
        split.setOnClickListener {
            val other = second
            if (other == null) {
                second = mount()
            } else {
                other.present(other.visibility == GONE)
            }
            split.text = if (second?.visibility == GONE) "Show second" else "Hide second"
        }
        open("topics")
    }

    private fun mount() = RenderPage(activity, session, name).also {
        mounts.addView(it, LayoutParams(LayoutParams.MATCH_PARENT, 0, 1f))
    }

    private fun open(source: String) {
        close()
        name = source
        split.text = "Split"
        if (source == "topics") {
            val data = FabricData(session)
            mounts.addView(ComposeView(activity).apply {
                setContent { LatestTopic(data, activity.filesDir) }
            })
        }
        mount()
    }

    override fun close() {
        for (index in 0 until mounts.childCount) {
            (mounts.getChildAt(index) as? RenderPage)?.close()
        }
        mounts.removeAllViews()
        second = null
    }
}

internal class RenderPage(
    private val activity: ComponentActivity,
    private val session: Session,
    name: String?,
    authorizedAddress: String? = null,
) : FrameLayout(activity), AutoCloseable {
    private val origin = "https://fabric.invalid/"
    private val browser = WebView(activity)
    private var closed = false
    private var ready = false
    private var surface: Session.Surface? = null
    private var channel: WebMessagePort? = null
    private var prompt: AlertDialog? = null

    private val loader = activity.lifecycleScope.launch {
        try {
            val (address, page) = withContext(Dispatchers.IO) {
                val source = if (name != null) {
                    JSONObject(File(activity.filesDir, "catalog.json").readText())
                        .getJSONObject("sources").getString(name)
                } else {
                    requireNotNull(authorizedAddress)
                }
                val bytes = activity.assets.open("render.html").use { it.readBytes() }
                source to verifiedDocument(bytes, BuildConfig.RENDER_HASH)
            }
            if (!closed) render(address, page)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            post { failed("Renderer unavailable") }
        }
    }

    @Suppress("SetJavaScriptEnabled")
    private fun render(address: String, page: String) {
        addView(browser)
        browser.settings.apply {
            allowContentAccess = false
            allowFileAccess = false
            blockNetworkLoads = true
            javaScriptEnabled = true
        }
        val served = AtomicBoolean(false)
        browser.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true

            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
                if (request.isForMainFrame && request.url.toString() == origin &&
                    served.compareAndSet(false, true)
                ) return WebResourceResponse("text/html", "UTF-8", page.byteInputStream())
                return WebResourceResponse("text/plain", "UTF-8", null)
            }

            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                failed("Renderer stopped")
                return true
            }

            override fun onPageFinished(view: WebView, url: String) {
                if (closed || surface != null) return
                if (!served.get() || url != origin || view.url != origin) return failed("Unexpected document")
                surface = session.Surface(
                    address,
                    { json -> activity.runOnUiThread { receive(json) } },
                    { activity.runOnUiThread { connect() } },
                )
            }
        }
        browser.loadUrl(origin)
    }

    private fun connect() {
        if (closed || channel != null) return
        val (local, remote) = browser.createWebMessageChannel()
        channel = local
        local.setWebMessageCallback(object : WebMessagePort.WebMessageCallback() {
            override fun onMessage(port: WebMessagePort, message: WebMessage) {
                if (closed || channel !== local) return
                val data = message.data ?: return failed("Invalid renderer message")
                if (surface?.send(data) != true) return failed("Host rejected message")
                if (!ready) {
                    ready = true
                    if (visibility != VISIBLE) present(false)
                }
            }
        })
        browser.postWebMessage(WebMessage("", arrayOf(remote)), Uri.parse(origin))
    }

    fun present(show: Boolean) {
        if (closed) return
        if (!show) dismiss()
        visibility = if (show) VISIBLE else GONE
        if (ready) {
            channel?.postMessage(WebMessage("""{"kind":"visibility","visible":$show}"""))
        }
    }

    private fun receive(json: String?) {
        if (closed) return
        if (json == null) return failed("Web subscription ended")
        try {
            val packet = JSONObject(json)
            val kind = packet.getString("kind")
            if (kind in setOf("changes", "close", "cancelled", "reset")) dismiss()
            if (kind == "confirm") {
                confirm(packet.getLong("seq"), packet.getLong("id"), packet.getString("text"))
            } else {
                val port = channel ?: return failed("Renderer is not connected")
                port.postMessage(WebMessage(json))
            }
        } catch (_: JSONException) {
            failed()
        }
    }

    private fun confirm(seq: Long, id: Long, terms: String) {
        if (prompt != null || terms.isBlank() || !isShown || !hasWindowFocus() ||
            !getGlobalVisibleRect(android.graphics.Rect())
        ) return failed()
        fun answer(dialog: DialogInterface, granted: Boolean) {
            if (closed || dialog !== prompt) return
            prompt = null
            if (surface?.answer(seq, id, granted) != true) failed()
        }
        prompt = AlertDialog.Builder(activity)
            .setTitle("Review Fabric action")
            .setMessage(terms)
            .setNegativeButton("Cancel") { dialog, _ -> answer(dialog, false) }
            .setPositiveButton("Confirm") { dialog, _ -> answer(dialog, true) }
            .setOnCancelListener { dialog -> answer(dialog, false) }
            .show().apply {
                getButton(DialogInterface.BUTTON_POSITIVE).filterTouchesWhenObscured = true
            }
    }

    private fun dismiss() {
        prompt?.dismiss()
        prompt = null
    }

    private fun failed(reason: String = "View unavailable") {
        if (closed) return
        close()
        addView(TextView(activity).apply { text = reason })
    }

    override fun close() {
        if (closed) return
        closed = true
        loader.cancel()
        dismiss()
        channel?.close()
        channel = null
        surface?.close()
        surface = null
        removeView(browser)
        browser.destroy()
    }
}
