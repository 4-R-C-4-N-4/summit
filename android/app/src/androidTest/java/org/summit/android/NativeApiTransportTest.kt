package org.summit.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Exercises [RoutedMobileOperations] over [NativeApiTransport] against a fake [NodeOps],
 *  verifying the full native op mapping. Needs org.json, so only runs on-device. */
@RunWith(AndroidJUnit4::class)
class NativeApiTransportTest {
    private class FakeNodeOps : NodeOps {
        var lastCall: String? = null
        var lastArgs: List<String> = emptyList()
        var peersResult = "{\"peers\":[]}"
        var trustResult = "{\"ok\":true}"
        var blockResult = "{\"ok\":true}"
        var sendResult = "{\"ok\":true,\"id\":\"m1\"}"
        var statusResult = "{\"state\":\"running\"}"
        var trustListResult = "{\"rules\":[]}"
        var trustPendingResult = "{\"pending\":[]}"
        var filesResult = "{\"received\":[],\"in_progress\":[]}"
        var messagesResult = "{\"peer_pubkey\":\"p\",\"messages\":[]}"
        var throwNotRunning = false
        override fun listPeers(): String { if (throwNotRunning) throw NodeNotRunningException(); lastCall = "listPeers"; lastArgs = emptyList(); return peersResult }
        override fun trustPeer(key: String): String { if (throwNotRunning) throw NodeNotRunningException(); lastCall = "trustPeer"; lastArgs = listOf(key); return trustResult }
        override fun blockPeer(key: String): String { if (throwNotRunning) throw NodeNotRunningException(); lastCall = "blockPeer"; lastArgs = listOf(key); return blockResult }
        override fun sendMessage(to: String, text: String): String { if (throwNotRunning) throw NodeNotRunningException(); lastCall = "sendMessage"; lastArgs = listOf(to, text); return sendResult }
        override fun status(): String { if (throwNotRunning) throw NodeNotRunningException(); lastCall = "status"; lastArgs = emptyList(); return statusResult }
        override fun trustList(): String { if (throwNotRunning) throw NodeNotRunningException(); lastCall = "trustList"; lastArgs = emptyList(); return trustListResult }
        override fun trustPending(): String { if (throwNotRunning) throw NodeNotRunningException(); lastCall = "trustPending"; lastArgs = emptyList(); return trustPendingResult }
        override fun files(): String { if (throwNotRunning) throw NodeNotRunningException(); lastCall = "files"; lastArgs = emptyList(); return filesResult }
        override fun messages(peer: String): String { if (throwNotRunning) throw NodeNotRunningException(); lastCall = "messages"; lastArgs = listOf(peer); return messagesResult }
    }

    private val validKey = "ab".repeat(32)

    private fun operations(ops: FakeNodeOps): MobileOperations = RoutedMobileOperations(NativeApiTransport(ops))

    private fun call(ops: FakeNodeOps, operation: String, args: JSONObject): JSONObject =
        operations(ops).execute(operation, args)

    @Test
    fun testGetPeersMapsToNodeOpsListPeers() {
        val ops = FakeNodeOps()
        val result = call(ops, "getPeers", JSONObject())
        assertEquals("listPeers", ops.lastCall)
        assertEquals(emptyList<String>(), ops.lastArgs)
        assertEquals(JSONObject(ops.peersResult).toString(), result.toString())
    }

    @Test
    fun testTrustPeerMapsToNodeOpsTrustPeerWithKey() {
        val ops = FakeNodeOps()
        val result = call(ops, "trustPeer", JSONObject().put("publicKey", validKey))
        assertEquals("trustPeer", ops.lastCall)
        assertEquals(listOf(validKey), ops.lastArgs)
        assertEquals(JSONObject(ops.trustResult).toString(), result.toString())
    }

    @Test
    fun testBlockPeerMapsToNodeOpsBlockPeerWithKey() {
        val ops = FakeNodeOps()
        val result = call(ops, "blockPeer", JSONObject().put("publicKey", validKey))
        assertEquals("blockPeer", ops.lastCall)
        assertEquals(listOf(validKey), ops.lastArgs)
        assertEquals(JSONObject(ops.blockResult).toString(), result.toString())
    }

    @Test
    fun testSendMessageMapsToNodeOpsSendMessageWithToAndText() {
        val ops = FakeNodeOps()
        val result = call(ops, "sendMessage", JSONObject().put("publicKey", validKey).put("text", "hello"))
        assertEquals("sendMessage", ops.lastCall)
        assertEquals(listOf(validKey, "hello"), ops.lastArgs)
        assertEquals(JSONObject(ops.sendResult).toString(), result.toString())
    }

    @Test
    fun testUppercaseKeyRejectedBeforeReachingNodeOps() {
        val ops = FakeNodeOps()
        try {
            call(ops, "trustPeer", JSONObject().put("publicKey", validKey.uppercase()))
            fail("expected rejection")
        } catch (_: IllegalArgumentException) {
            // expected
        }
        assertEquals(null, ops.lastCall)
    }

    @Test
    fun testSixtyThreeCharKeyRejectedBeforeReachingNodeOps() {
        val ops = FakeNodeOps()
        val shortKey = validKey.substring(0, 63)
        try {
            call(ops, "blockPeer", JSONObject().put("publicKey", shortKey))
            fail("expected rejection")
        } catch (_: IllegalArgumentException) {
            // expected
        }
        assertEquals(null, ops.lastCall)
    }

    @Test
    fun testOverLongTextRejectedBeforeReachingNodeOps() {
        val ops = FakeNodeOps()
        val tooLong = "a".repeat(4097)
        try {
            call(ops, "sendMessage", JSONObject().put("publicKey", validKey).put("text", tooLong))
            fail("expected rejection")
        } catch (_: IllegalArgumentException) {
            // expected
        }
        assertEquals(null, ops.lastCall)
    }

    @Test
    fun testComputeOperationRejected() {
        // "compute" is not a known RoutedMobileOperations operation at all, so it must be
        // rejected before ever reaching NativeApiTransport/NodeOps.
        val ops = FakeNodeOps()
        try {
            call(ops, "compute", JSONObject())
            fail("expected rejection")
        } catch (_: IllegalArgumentException) {
            // expected
        }
        assertEquals(null, ops.lastCall)
    }

    @Test
    fun testUnknownOperationRejected() {
        val ops = FakeNodeOps()
        try {
            call(ops, "doSomethingElse", JSONObject())
            fail("expected rejection")
        } catch (_: IllegalArgumentException) {
            // expected
        }
        assertEquals(null, ops.lastCall)
    }

    @Test
    fun testGetStatusMapsToNodeOpsStatus() {
        val ops = FakeNodeOps()
        val result = call(ops, "getStatus", JSONObject())
        assertEquals("status", ops.lastCall)
        assertEquals(JSONObject(ops.statusResult).toString(), result.toString())
    }

    @Test
    fun testGetTrustMapsToNodeOpsTrustList() {
        val ops = FakeNodeOps()
        val result = call(ops, "getTrust", JSONObject())
        assertEquals("trustList", ops.lastCall)
        assertEquals(JSONObject(ops.trustListResult).toString(), result.toString())
    }

    @Test
    fun testGetTrustPendingMapsToNodeOpsTrustPending() {
        val ops = FakeNodeOps()
        val result = call(ops, "getTrustPending", JSONObject())
        assertEquals("trustPending", ops.lastCall)
        assertEquals(JSONObject(ops.trustPendingResult).toString(), result.toString())
    }

    @Test
    fun testGetFilesMapsToNodeOpsFiles() {
        val ops = FakeNodeOps()
        val result = call(ops, "getFiles", JSONObject())
        assertEquals("files", ops.lastCall)
        assertEquals(JSONObject(ops.filesResult).toString(), result.toString())
    }

    @Test
    fun testGetMessagesMapsToNodeOpsMessagesWithPeerKey() {
        val ops = FakeNodeOps()
        val result = call(ops, "getMessages", JSONObject().put("peerPublicKey", validKey))
        assertEquals("messages", ops.lastCall)
        assertEquals(listOf(validKey), ops.lastArgs)
        assertEquals(JSONObject(ops.messagesResult).toString(), result.toString())
    }

    @Test
    fun testGetMessagesRejectsInvalidPeerKeyBeforeReachingNodeOps() {
        val ops = FakeNodeOps()
        try {
            call(ops, "getMessages", JSONObject().put("peerPublicKey", "not-hex"))
            fail("expected rejection")
        } catch (_: IllegalArgumentException) {
            // expected
        }
        assertEquals(null, ops.lastCall)
    }

    @Test
    fun testNodeNotRunningExceptionBecomesErrorReplyNotCrash() {
        val ops = FakeNodeOps().apply { throwNotRunning = true }
        val adapter = MobileAdapter { operations(ops) }
        val reply = adapter.reply(JSONObject().put("id", 1).put("operation", "getPeers").put("args", JSONObject()).toString())
        assertFalse(reply == null)
        val json = JSONObject(reply!!)
        assertFalse(json.getBoolean("ok"))
        assertEquals("Mobile request failed", json.getString("error"))
    }

    private fun fail(message: String): Nothing = org.junit.Assert.fail(message) as Nothing
}
