/** Exercises the disposable loopback fixture through native and browser controls. */

package dev.commonfabric.ui

import android.content.ContextWrapper
import android.content.Intent
import android.os.SystemClock
import androidx.core.util.AtomicFile
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import java.io.File
import java.io.IOException
import org.json.JSONException
import org.json.JSONObject
import org.junit.Assert.assertThrows
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class EmbeddedViewTest {
    private val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())

    private fun find(selector: BySelector): UiObject2 =
        requireNotNull(device.wait(Until.findObject(selector), 30_000)) { "Missing $selector" }

    private fun text(value: String) = find(By.text(value))

    private fun both(value: String) {
        val selector = By.text(value)
        check(device.wait({ it.findObjects(selector).size == 2 }, 30_000)) {
            "Both web views must display $value"
        }
    }

    @Test
    fun onlyTheLiveSessionCanReplaceTheWidget() {
        val app = InstrumentationRegistry.getInstrumentation().targetContext
        val dir = java.nio.file.Files.createTempDirectory(app.cacheDir.toPath(), "widget").toFile()
        val snapshot = File(dir, "widget.json")
        var refreshes = 0
        val context = object : ContextWrapper(app) {
            override fun getFilesDir() = dir
            override fun sendBroadcast(intent: Intent) {
                check(intent.component?.className == Widget::class.java.name)
                refreshes++
            }
        }
        fun frame(id: Int) = """{
            "status":"current","root":{"kind":"widget-stack","text":"Public","extra":"omit",
            "children":[{"kind":"widget-link","text":"Title","key":"Detail","value":$id,"extra":"omit"}]}
        }"""
        try {
            val live = Widget.Publisher()
            for (id in 1..2) {
                live.update(context, frame(id))
                val raw = Widget.readPublished(snapshot)
                check("omit" !in raw)
                val time = JSONObject(raw).getLong("time")
                val root = Widget.readCurrent(snapshot, time + 3_599_999)
                check(root.getString("text") == "Public")
                check(root.getJSONArray("children").getJSONObject(0).getInt("value") == id)
                assertThrows(JSONException::class.java) { Widget.readCurrent(snapshot, time - 1) }
                assertThrows(JSONException::class.java) { Widget.readCurrent(snapshot, time + 3_600_000) }
            }
            live.update(context, frame(3).replace("current", "stored"))
            check(!snapshot.exists())
            live.update(context, frame(4))
            live.update(context, null)
            check(!snapshot.exists())
            live.update(context, frame(5))
            check(snapshot.exists())
            live.withdraw(context)
            live.update(context, frame(6))
            check(!snapshot.exists() && refreshes == 7)
            val next = Widget.Publisher()
            next.update(context, frame(7))
            live.update(context, null)
            check(snapshot.exists())
            next.stop()
            next.update(context, null)
            check(snapshot.exists() && refreshes == 8)
            snapshot.writeText("{")
            assertThrows(JSONException::class.java) { Widget.readCurrent(snapshot, 0) }
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun readingTheWidgetCannotInterruptPublication() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val file = AtomicFile(File.createTempFile("widget", ".json", context.cacheDir))
        try {
            file.finishWrite(file.startWrite().apply { write("first".toByteArray()) })
            val pending = file.startWrite()
            try {
                pending.write("second".toByteArray())
                check(Widget.readPublished(file.baseFile) == "first")
            } finally {
                file.finishWrite(pending)
            }
            check(Widget.readPublished(file.baseFile) == "second")
            file.delete()
            assertThrows(IOException::class.java) { Widget.readPublished(file.baseFile) }
        } finally {
            file.delete()
        }
    }

    @Test
    fun closingDuringRotationCannotReopenTheWidget() {
        assumeTrue(InstrumentationRegistry.getArguments().getString("fixture") == "disposable")
        val app = InstrumentationRegistry.getInstrumentation().targetContext
        val snapshot = File(app.filesDir, "widget.json")
        ActivityScenario.launch(Panel::class.java).use { scenario ->
            check(device.wait({ snapshot.exists() }, 30_000))
            if (!device.hasObject(By.text("Storage"))) {
                device.swipe(device.displayWidth - 30, text("Topics").visibleCenter.y, 20,
                    text("Topics").visibleCenter.y, 12)
            }
            text("Storage").click()
            if (device.wait(Until.hasObject(By.text("Allow local storage")), 3_000)) {
                text("Allow local storage").click()
            }
            text("Remove local storage")
            val key = checkNotNull(app.noBackupFilesDir.listFiles()).single {
                it.name.startsWith("dev.commonfabric.ui.replica.v1.")
            }
            // Hold the store's monitor until a replacement activity has started.
            synchronized(Replica) {
                text("Close session and forget local copy").click()
                check(device.wait({ !snapshot.exists() }, 10_000))
                scenario.recreate()
                scenario.onActivity {
                    check(ViewModelProvider(it)[StorageChange::class.java].busy)
                }
            }
            check(device.wait({ scenario.state == Lifecycle.State.DESTROYED }, 10_000))
            check(!key.exists())
            check(!snapshot.exists())
        }
    }

    @Test
    fun oneLeaseFeedsNativeTopicsAndTwoIndependentBrowserMounts() {
        // The test changes the fictional light. Require an explicit lab fixture.
        assumeTrue(InstrumentationRegistry.getArguments().getString("fixture") == "disposable")
        ActivityScenario.launch(Panel::class.java).use {
            text("Web").click()
            find(By.textStartsWith("Latest · #"))
            text("Activity")
            text("Words").click()
            text("Activity").click()
            device.findObjects(By.text("Studio light")).last().click()
            text("Adjustable")
            text("Split").click()
            both("20% brightness")
            text("High").click()
            both("90% brightness")

            text("Hide second").click()
            text("Low").click()
            text("20% brightness")
            // Exercise the ten-second occlusion interval in T-CLIENT-34.
            SystemClock.sleep(10_000)
            text("Show second").click()
            both("20% brightness")
            text("Lock this light").click()
            text("Review Fabric action")
            find(By.res("android", "button2")).click()
            both("Adjustable")
            text("Lock this light").click()
            text("Review Fabric action")
            find(By.res("android", "button1")).click()
            both("Locked")
        }
    }
}
