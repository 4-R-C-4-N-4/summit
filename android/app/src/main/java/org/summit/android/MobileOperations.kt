package org.summit.android

import org.json.JSONObject

/** Typed bridge operations. A transport must authenticate a verified generation-bound connection. */
internal interface MobileOperations {
    fun execute(operation: String, args: JSONObject): JSONObject
}

internal interface VerifiedApiTransport {
    fun get(route: ApiRoute): JSONObject
    fun post(route: ApiRoute, body: JSONObject): JSONObject
}

/** Only these fixed API routes may cross the native boundary. */
internal sealed class ApiRoute {
    object Status : ApiRoute()
    object Peers : ApiRoute()
    object Trust : ApiRoute()
    object TrustPending : ApiRoute()
    object Files : ApiRoute()
    object TrustAdd : ApiRoute()
    object TrustBlock : ApiRoute()
    data class Messages(val peer: String) : ApiRoute()
    object SendMessage : ApiRoute()
}

internal class RoutedMobileOperations(private val transport: VerifiedApiTransport) : MobileOperations {
    override fun execute(operation: String, args: JSONObject): JSONObject {
        // Lowercase-only 64 hex chars: matches the exact key format produced by
        // the node and avoids ambiguity before the value ever reaches native code.
        fun key(name: String): String = args.getString(name).also { require(it.matches(Regex("[0-9a-f]{64}"))) { "Invalid public key" } }
        fun text(): String = args.getString("text").also { require(it.isNotEmpty() && it.length <= 4096) { "Invalid message text" } }
        return when (operation) {
            "getStatus" -> transport.get(ApiRoute.Status)
            "getPeers" -> transport.get(ApiRoute.Peers)
            "getTrust" -> transport.get(ApiRoute.Trust)
            "getTrustPending" -> transport.get(ApiRoute.TrustPending)
            "getFiles" -> transport.get(ApiRoute.Files)
            "trustPeer" -> transport.post(ApiRoute.TrustAdd, JSONObject().put("public_key", key("publicKey")))
            "blockPeer" -> transport.post(ApiRoute.TrustBlock, JSONObject().put("public_key", key("publicKey")))
            "getMessages" -> transport.get(ApiRoute.Messages(key("peerPublicKey")))
            "sendMessage" -> transport.post(ApiRoute.SendMessage, JSONObject().put("to", key("publicKey")).put("text", text()))
            else -> throw IllegalArgumentException("Unsupported request")
        }
    }
}

/** Backs [VerifiedApiTransport] with the native mobile control calls. Routes the native
 *  side does not implement (generic requests, URLs, compute, file sending) are rejected
 *  here rather than silently faked. */
internal class NativeApiTransport(private val ops: NodeOps) : VerifiedApiTransport {
    override fun get(route: ApiRoute): JSONObject = when (route) {
        ApiRoute.Status -> JSONObject(ops.status())
        ApiRoute.Peers -> JSONObject(ops.listPeers())
        ApiRoute.Trust -> JSONObject(ops.trustList())
        ApiRoute.TrustPending -> JSONObject(ops.trustPending())
        ApiRoute.Files -> JSONObject(ops.files())
        is ApiRoute.Messages -> JSONObject(ops.messages(route.peer))
        else -> throw UnsupportedOperationException("Unsupported on mobile")
    }
    override fun post(route: ApiRoute, body: JSONObject): JSONObject = when (route) {
        ApiRoute.TrustAdd -> JSONObject(ops.trustPeer(body.getString("public_key")))
        ApiRoute.TrustBlock -> JSONObject(ops.blockPeer(body.getString("public_key")))
        ApiRoute.SendMessage -> JSONObject(ops.sendMessage(body.getString("to"), body.getString("text")))
        else -> throw UnsupportedOperationException("Unsupported on mobile")
    }
}
