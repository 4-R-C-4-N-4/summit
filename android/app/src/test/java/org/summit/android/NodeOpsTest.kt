package org.summit.android

import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import org.junit.Assert.*
import org.junit.Test

private class RecordingBridge : NativeBridgeOps {
    var generation: Long? = null
    var key: String? = null
    var to: String? = null
    var text: String? = null
    @Volatile var failWith: Throwable? = null
    override fun listPeers(generation: Long): String {
        failWith?.let { throw it }
        this.generation = generation
        return "{\"peers\":[]}"
    }
    override fun trustPeer(generation: Long, key: String): String {
        failWith?.let { throw it }
        this.generation = generation; this.key = key
        return "{\"ok\":true}"
    }
    override fun blockPeer(generation: Long, key: String): String {
        failWith?.let { throw it }
        this.generation = generation; this.key = key
        return "{\"ok\":true}"
    }
    override fun sendMessage(generation: Long, to: String, text: String): String {
        failWith?.let { throw it }
        this.generation = generation; this.to = to; this.text = text
        return "{\"sent\":true}"
    }
    var statusResult = "{\"state\":\"running\"}"
    var trustListResult = "{\"rules\":[]}"
    var trustPendingResult = "{\"pending\":[]}"
    var filesResult = "{\"received\":[],\"in_progress\":[]}"
    var peerArg: String? = null
    override fun status(generation: Long): String { failWith?.let { throw it }; this.generation = generation; return statusResult }
    override fun trustList(generation: Long): String { failWith?.let { throw it }; this.generation = generation; return trustListResult }
    override fun trustPending(generation: Long): String { failWith?.let { throw it }; this.generation = generation; return trustPendingResult }
    override fun files(generation: Long): String { failWith?.let { throw it }; this.generation = generation; return filesResult }
    override fun messages(generation: Long, peer: String): String { failWith?.let { throw it }; this.generation = generation; this.peerArg = peer; return "{\"peer_pubkey\":\"$peer\",\"messages\":[]}" }
}

class NodeOpsTest {
    @Test fun refusesWhenNotRunning() {
        val executor = Executors.newSingleThreadExecutor()
        val ops = NativeNodeOps({ null }, executor, RecordingBridge())
        try {
            try { ops.listPeers(); fail("expected NodeNotRunningException") } catch (e: NodeNotRunningException) {}
            try { ops.trustPeer("a".repeat(64)); fail("expected NodeNotRunningException") } catch (e: NodeNotRunningException) {}
            try { ops.blockPeer("a".repeat(64)); fail("expected NodeNotRunningException") } catch (e: NodeNotRunningException) {}
            try { ops.sendMessage("a".repeat(64), "hi"); fail("expected NodeNotRunningException") } catch (e: NodeNotRunningException) {}
        } finally { executor.shutdown() }
    }

    @Test fun dispatchesOntoProvidedExecutorWithCurrentGeneration() {
        val executor = Executors.newSingleThreadExecutor()
        val bridge = RecordingBridge()
        val callingThread = Thread.currentThread()
        var sawDifferentThread = false
        val customExecutor = Executors.newSingleThreadExecutor { r -> Thread { sawDifferentThread = Thread.currentThread() != callingThread; r.run() } }
        try {
            val ops = NativeNodeOps({ 42L }, customExecutor, bridge)
            val result = ops.listPeers()
            assertEquals("{\"peers\":[]}", result)
            assertEquals(42L, bridge.generation)
            assertTrue(sawDifferentThread)
        } finally { executor.shutdown(); customExecutor.shutdown() }
    }

    @Test fun propagatesNativeExceptionsForStaleGenerations() {
        val executor = Executors.newSingleThreadExecutor()
        val bridge = RecordingBridge().apply { failWith = IllegalStateException("stale generation") }
        try {
            val ops = NativeNodeOps({ 7L }, executor, bridge)
            try { ops.listPeers(); fail("expected IllegalStateException") } catch (e: IllegalStateException) {
                assertEquals("stale generation", e.message)
            }
        } finally { executor.shutdown() }
    }

    @Test fun refusesOnceExecutorIsShutDown() {
        val executor = Executors.newSingleThreadExecutor()
        executor.shutdown()
        val ops = NativeNodeOps({ 1L }, executor, RecordingBridge())
        try { ops.listPeers(); fail("expected NodeNotRunningException") } catch (e: NodeNotRunningException) {}
    }

    @Test fun routesTrustBlockAndSendArgumentsThrough() {
        val executor = Executors.newSingleThreadExecutor()
        val bridge = RecordingBridge()
        try {
            val ops = NativeNodeOps({ 5L }, executor, bridge)
            ops.trustPeer("b".repeat(64))
            assertEquals("b".repeat(64), bridge.key)
            ops.blockPeer("c".repeat(64))
            assertEquals("c".repeat(64), bridge.key)
            ops.sendMessage("d".repeat(64), "hello there")
            assertEquals("d".repeat(64), bridge.to)
            assertEquals("hello there", bridge.text)
        } finally { executor.shutdown() }
    }

    @Test fun rejectsKeysThatAreNotExactly64LowercaseHexChars() {
        val executor = Executors.newSingleThreadExecutor()
        val bridge = RecordingBridge()
        try {
            val ops = NativeNodeOps({ 1L }, executor, bridge)
            val good = "a".repeat(64)
            for (bad in listOf(good.uppercase(), good.dropLast(1), good + "a", "z".repeat(64), "not-hex")) {
                try { ops.trustPeer(bad); fail("expected rejection for '$bad'") } catch (e: IllegalArgumentException) {}
            }
            assertNull("native bridge must never see a rejected key", bridge.key)
            ops.trustPeer(good)
            assertEquals(good, bridge.key)
        } finally { executor.shutdown() }
    }

    @Test fun dispatchesReadOpsWithCurrentGeneration() {
        val executor = Executors.newSingleThreadExecutor()
        val bridge = RecordingBridge()
        try {
            val ops = NativeNodeOps({ 9L }, executor, bridge)
            assertEquals(bridge.statusResult, ops.status())
            assertEquals(9L, bridge.generation)
            assertEquals(bridge.trustListResult, ops.trustList())
            assertEquals(bridge.trustPendingResult, ops.trustPending())
            assertEquals(bridge.filesResult, ops.files())
        } finally { executor.shutdown() }
    }

    @Test fun messagesValidatesPeerKeyBeforeReachingNative() {
        val executor = Executors.newSingleThreadExecutor()
        val bridge = RecordingBridge()
        try {
            val ops = NativeNodeOps({ 3L }, executor, bridge)
            try { ops.messages("not-hex"); fail("expected rejection") } catch (e: IllegalArgumentException) {}
            assertNull(bridge.peerArg)
            val good = "e".repeat(64)
            val result = ops.messages(good)
            assertEquals(good, bridge.peerArg)
            assertTrue(result.contains(good))
        } finally { executor.shutdown() }
    }

    @Test fun boundsMessageTextTo4096CharsBeforeReachingNative() {
        val executor = Executors.newSingleThreadExecutor()
        val bridge = RecordingBridge()
        try {
            val ops = NativeNodeOps({ 1L }, executor, bridge)
            val key = "a".repeat(64)
            try { ops.sendMessage(key, "x".repeat(4097)); fail("expected rejection of oversize text") } catch (e: IllegalArgumentException) {}
            assertNull("native bridge must never see rejected text", bridge.text)
            ops.sendMessage(key, "x".repeat(4096))
            assertEquals(4096, bridge.text!!.length)
            try { ops.sendMessage(key, ""); fail("expected rejection of empty text") } catch (e: IllegalArgumentException) {}
        } finally { executor.shutdown() }
    }
}
