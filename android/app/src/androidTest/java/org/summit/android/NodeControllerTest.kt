package org.summit.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@RunWith(AndroidJUnit4::class)
class NodeControllerTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()

    private class Links : LinkSource {
        var callback: ((Link?) -> Unit)? = null
        var held = false
        override fun start(changed: (Link?) -> Unit) { callback = changed }
        override fun stop() { callback = null }
        override fun acquire() { check(!held); held = true }
        override fun release() { held = false }
        fun emit(link: Link?) { callback?.invoke(link) }
    }

    private class Backend : NodeBackend {
        val starts = mutableListOf<Link>()
        val cancels = mutableListOf<Long>()
        val joins = mutableListOf<Long>()
        @Volatile var gate: CountDownLatch? = null
        @Volatile var result = "{\"state\":\"running\",\"port\":1234,\"bearer\":\"secret\"}"
        override fun start(link: Link): Long { starts.add(link); return starts.size.toLong() }
        override fun poll(id: Long) = result
        override fun cancel(id: Long) { cancels.add(id) }
        override fun join(id: Long) { gate?.await(5, TimeUnit.SECONDS); synchronized(joins) { joins.add(id) } }
    }

    private fun main(block: () -> Unit) = instrumentation.runOnMainSync(block)

    private fun await(condition: () -> Boolean) {
        val deadline = System.currentTimeMillis() + 5000
        while (System.currentTimeMillis() < deadline) {
            var done = false
            main { done = condition() }
            if (done) return
            Thread.sleep(20)
        }
        fail("Timed out waiting for controller")
    }

    @Test
    fun testLinkReplacementWaitsForJoinAndCycles() {
        val links = Links(); val backend = Backend(); val reports = mutableListOf<String>()
        val controller = NodeController(links, backend, { true }, { reports.add(it) })
        val first = Link("wifi0", 1); val second = Link("wifi1", 2)
        val gate = CountDownLatch(1); backend.gate = gate
        main { controller.start(); links.emit(first) }
        await { reports.contains("Sharing") }
        main { links.emit(second) }
        assertEquals(listOf(1L), backend.cancels)
        assertEquals(listOf(first), backend.starts)
        gate.countDown()
        await { backend.starts.size == 2 }
        assertEquals(second, backend.starts.last())
        repeat(3) {
            main { controller.stop() }
            await { !links.held }
            main { controller.start(); links.emit(first) }
            await { links.held }
        }
        main { controller.stop() }
        await { !links.held }
        main { controller.close() }
        assertEquals(backend.starts.size, synchronized(backend.joins) { backend.joins.size })
        assertFalse(reports.any { it.contains("secret") || it.contains("1234") })
    }

    @Test
    fun testPermissionRevocationCancelsAndReleases() {
        val links = Links(); val backend = Backend(); var permitted = true
        val controller = NodeController(links, backend, { permitted }, {})
        main { controller.start(); links.emit(Link("wifi0", 1)) }
        await { links.held }
        main { permitted = false; links.emit(Link("wifi0", 1)) }
        await { !links.held }
        assertEquals(listOf(1L), backend.cancels)
        assertEquals(listOf(1L), synchronized(backend.joins) { backend.joins.toList() })
        main { controller.close() }
    }
}
