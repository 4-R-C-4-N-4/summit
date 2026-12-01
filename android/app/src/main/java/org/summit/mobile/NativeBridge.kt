package org.summit.mobile

/** JNI contract implemented by crates/summit-jni. Loading is deferred until first use. */
object NativeBridge {
    init { System.loadLibrary("summit_jni") }
    external fun start(interfaceName: String, interfaceIndex: Int, identityPath: String, trustPath: String, cachePath: String, receivePath: String): Long
    external fun cancel(generation: Long)
    external fun poll(generation: Long): String
    external fun stopAndJoin(generation: Long)

    // In-process mobile control — dispatched straight into the running
    // node's authenticated API router, no socket and no bearer token ever
    // leave native memory.
    external fun listPeers(generation: Long): String
    external fun trustPeer(generation: Long, key: String): String
    external fun blockPeer(generation: Long, key: String): String
    external fun sendMessage(generation: Long, to: String, text: String): String
    external fun status(generation: Long): String
    external fun trustList(generation: Long): String
    external fun trustPending(generation: Long): String
    external fun files(generation: Long): String
    external fun messages(generation: Long, peer: String): String
}
