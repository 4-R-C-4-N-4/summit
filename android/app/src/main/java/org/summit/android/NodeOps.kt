package org.summit.android

import java.util.concurrent.ExecutionException
import java.util.concurrent.ExecutorService
import java.util.concurrent.RejectedExecutionException

/** Thrown by [NodeOps] when the node is not RUNNING or the generation changed underneath the call. */
internal class NodeNotRunningException : Exception("Node is not running")

/** Typed boundary for the four in-process mobile control calls. Implementations must refuse
 *  when the node is not in the RUNNING phase for the current generation, and must perform the
 *  blocking native call off the caller's thread. */
internal interface NodeOps {
    fun listPeers(): String
    fun trustPeer(key: String): String
    fun blockPeer(key: String): String
    fun sendMessage(to: String, text: String): String
    fun status(): String
    fun trustList(): String
    fun trustPending(): String
    fun files(): String
    fun messages(peer: String): String
}

/** Binds [org.summit.mobile.NativeBridge]'s mobile calls to whatever generation is currently
 *  RUNNING, as reported by [generation]. New calls are refused once [generation] returns null
 *  (service stopping) without ever reaching native code; calls already dispatched to [executor]
 *  are left to finish. The native side independently rejects stale/unknown generations with
 *  IllegalStateException, which callers of this class should expect to propagate uncaught. */
internal class NativeNodeOps(
    private val generation: () -> Long?,
    private val executor: ExecutorService,
    private val bridge: NativeBridgeOps = RealNativeBridgeOps,
) : NodeOps {
    private val keyPattern = Regex("[0-9a-f]{64}")
    private fun validKey(key: String): String {
        require(keyPattern.matches(key)) { "Invalid public key" }
        return key
    }
    private fun validText(text: String): String {
        require(text.isNotEmpty() && text.length <= 4096) { "Invalid message text" }
        return text
    }
    private fun <T> dispatch(block: (Long) -> T): T {
        val gen = generation() ?: throw NodeNotRunningException()
        val future = try { executor.submit<T> { block(gen) } } catch (_: RejectedExecutionException) { throw NodeNotRunningException() }
        return try { future.get() } catch (e: ExecutionException) { throw (e.cause ?: e) }
    }
    override fun listPeers(): String = dispatch { gen -> bridge.listPeers(gen) }
    override fun trustPeer(key: String): String = dispatch { gen -> bridge.trustPeer(gen, validKey(key)) }
    override fun blockPeer(key: String): String = dispatch { gen -> bridge.blockPeer(gen, validKey(key)) }
    override fun sendMessage(to: String, text: String): String = dispatch { gen -> bridge.sendMessage(gen, validKey(to), validText(text)) }
    override fun status(): String = dispatch { gen -> bridge.status(gen) }
    override fun trustList(): String = dispatch { gen -> bridge.trustList(gen) }
    override fun trustPending(): String = dispatch { gen -> bridge.trustPending(gen) }
    override fun files(): String = dispatch { gen -> bridge.files(gen) }
    override fun messages(peer: String): String = dispatch { gen -> bridge.messages(gen, validKey(peer)) }
}

/** Narrow seam over [org.summit.mobile.NativeBridge] so JVM unit tests can run without the
 *  native library loaded. */
internal interface NativeBridgeOps {
    fun listPeers(generation: Long): String
    fun trustPeer(generation: Long, key: String): String
    fun blockPeer(generation: Long, key: String): String
    fun sendMessage(generation: Long, to: String, text: String): String
    fun status(generation: Long): String
    fun trustList(generation: Long): String
    fun trustPending(generation: Long): String
    fun files(generation: Long): String
    fun messages(generation: Long, peer: String): String
}

internal object RealNativeBridgeOps : NativeBridgeOps {
    override fun listPeers(generation: Long) = org.summit.mobile.NativeBridge.listPeers(generation)
    override fun trustPeer(generation: Long, key: String) = org.summit.mobile.NativeBridge.trustPeer(generation, key)
    override fun blockPeer(generation: Long, key: String) = org.summit.mobile.NativeBridge.blockPeer(generation, key)
    override fun sendMessage(generation: Long, to: String, text: String) = org.summit.mobile.NativeBridge.sendMessage(generation, to, text)
    override fun status(generation: Long) = org.summit.mobile.NativeBridge.status(generation)
    override fun trustList(generation: Long) = org.summit.mobile.NativeBridge.trustList(generation)
    override fun trustPending(generation: Long) = org.summit.mobile.NativeBridge.trustPending(generation)
    override fun files(generation: Long) = org.summit.mobile.NativeBridge.files(generation)
    override fun messages(generation: Long, peer: String) = org.summit.mobile.NativeBridge.messages(generation, peer)
}
