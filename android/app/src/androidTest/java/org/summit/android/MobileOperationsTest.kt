package org.summit.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class MobileOperationsTest {
    @Test
    fun testTypedOperationsMapRequestsAndReturnResults() {
        val key = "ab".repeat(32)
        val result = JSONObject().put("marker", "server result")
        var route: ApiRoute? = null
        var body: JSONObject? = null
        val transport = object : VerifiedApiTransport {
            override fun get(routeValue: ApiRoute): JSONObject { route = routeValue; body = null; return result }
            override fun post(routeValue: ApiRoute, bodyValue: JSONObject): JSONObject { route = routeValue; body = bodyValue; return result }
        }
        val adapter = MobileAdapter { RoutedMobileOperations(transport) }
        fun call(operation: String, args: JSONObject): JSONObject = JSONObject(adapter.reply(JSONObject().put("id", 1).put("operation", operation).put("args", args).toString())!!)
        for ((operation, expected) in listOf("getStatus" to ApiRoute.Status, "getPeers" to ApiRoute.Peers, "getTrust" to ApiRoute.Trust, "getTrustPending" to ApiRoute.TrustPending, "getFiles" to ApiRoute.Files)) {
            val reply = call(operation, JSONObject())
            assertEquals(expected, route)
            assertEquals("server result", reply.getJSONObject("value").getString("marker"))
        }
        for ((operation, expected) in listOf("trustPeer" to ApiRoute.TrustAdd, "blockPeer" to ApiRoute.TrustBlock)) {
            assertTrue(call(operation, JSONObject().put("publicKey", key)).getBoolean("ok"))
            assertEquals(expected, route)
            assertEquals(key, body!!.getString("public_key"))
        }
        call("getMessages", JSONObject().put("peerPublicKey", key))
        assertEquals(ApiRoute.Messages(key), route)
        call("sendMessage", JSONObject().put("publicKey", key).put("text", "hello"))
        assertEquals(ApiRoute.SendMessage, route)
        assertEquals(key, body!!.getString("to"))
        assertEquals("hello", body!!.getString("text"))
        assertFalse(call("getMessages", JSONObject().put("peerPublicKey", "../trust")).getBoolean("ok"))
    }
}
