package org.summit.android

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiManager
import android.os.Handler
import android.os.Looper
import org.json.JSONObject
import org.summit.mobile.NativeBridge
import java.net.NetworkInterface
import java.util.concurrent.Executors

internal data class Link(val name: String, val index: Int)
internal interface NodeBackend {
    fun start(link: Link): Long
    fun poll(id: Long): String
    fun cancel(id: Long)
    fun join(id: Long)
}
internal interface LinkSource {
    fun start(changed: (Link?) -> Unit)
    fun stop()
    fun acquire()
    fun release()
}
internal class NativeNode(private val context: Context) : NodeBackend {
    override fun start(link: Link): Long {
        val files = context.filesDir
        val receive = java.io.File(files, "received").apply { mkdirs() }
        return NativeBridge.start(link.name, link.index, java.io.File(files, "identity.key").absolutePath,
            java.io.File(files, "trust.json").absolutePath, context.cacheDir.absolutePath, receive.absolutePath)
    }
    override fun poll(id: Long) = NativeBridge.poll(id)
    override fun cancel(id: Long) = NativeBridge.cancel(id)
    override fun join(id: Long) = NativeBridge.stopAndJoin(id)
}
internal class WifiLinks(context: Context) : LinkSource {
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)
    private val wifi = context.applicationContext.getSystemService(WifiManager::class.java)
    private val lock = wifi.createMulticastLock("summit-discovery").apply { setReferenceCounted(false) }
    private val handler = Handler(Looper.getMainLooper())
    private val networks = linkedSetOf<Network>()
    private var changed: ((Link?) -> Unit)? = null
    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) { handler.post { networks.add(network); update() } }
        override fun onLinkPropertiesChanged(network: Network, properties: android.net.LinkProperties) { handler.post { networks.add(network); update() } }
        override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) { handler.post { update() } }
        override fun onLost(network: Network) { handler.post { networks.remove(network); update() } }
    }
    private fun update() {
        val link = networks.firstNotNullOfOrNull { network ->
            val caps = connectivity.getNetworkCapabilities(network)
            if (caps?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) != true) null else {
                val name = connectivity.getLinkProperties(network)?.interfaceName
                val index = try { name?.let { NetworkInterface.getByName(it)?.index } } catch (_: Exception) { null }
                if (name != null && index != null && index > 0) Link(name, index) else null
            }
        }
        changed?.invoke(link)
    }
    override fun start(changed: (Link?) -> Unit) {
        this.changed = changed
        connectivity.registerNetworkCallback(NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_WIFI).build(), callback)
    }
    override fun stop() { changed = null; connectivity.unregisterNetworkCallback(callback); networks.clear() }
    override fun acquire() { lock.acquire() }
    override fun release() { if (lock.isHeld) lock.release() }
}

/** All methods and callbacks are confined to the main thread; native join runs off it. */
internal class NodeController(private val links: LinkSource, private val node: NodeBackend,
    private val permitted: () -> Boolean, private val report: (String) -> Unit) {
    private val state = Lifecycle()
    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor()
    private var link: Link? = null
    private var activeLink: Link? = null
    private var id: Long? = null
    private var watching = false
    private var closed = false
    private var joinFailed = false
    /** Thread-safe snapshot of the native generation while RUNNING, for [NodeOps] callers on
     *  background threads; null whenever a new mobile call must be refused. */
    private val activeGeneration = java.util.concurrent.atomic.AtomicReference<Long?>(null)
    fun currentGeneration(): Long? = activeGeneration.get()
    private val poll = object : Runnable {
        override fun run() {
            if (!permitted()) { failPermission(); return }
            val current = id ?: return
            try {
                when (JSONObject(node.poll(current)).getString("state")) {
                    "running" -> { state.started(state.generation); activeGeneration.set(current); report("Sharing") }
                    "failed", "stopped" -> { state.failed(state.generation, "Node stopped"); cleanup() ; return }
                }
            } catch (_: Throwable) { state.failed(state.generation, "Node unavailable"); cleanup(); return }
            main.postDelayed(this, 500)
        }
    }
    fun start() {
        if (closed || joinFailed) return
        if (!permitted()) { report("Local network permission required"); stop(); return }
        if (state.phase != Lifecycle.Phase.STOPPED && state.phase != Lifecycle.Phase.FAILED) return
        state.start(); report("Waiting for Wi-Fi")
        try {
            if (!watching) { watching = true; links.start { onLink(it) } }
            maybeStart()
        } catch (_: Exception) { if (watching) { try { links.stop() } catch (_: Exception) {} }; watching = false; state.stop(); report("Wi-Fi unavailable") }
    }
    private fun onLink(value: Link?) {
        if (closed || !watching) return
        if (!permitted()) { failPermission(); return }
        link = value
        if (activeLink != null && activeLink != value) { state.linkLost(state.generation); cleanup() }
        else maybeStart()
    }
    private fun maybeStart() {
        val selected = link ?: return
        val token = state.linkReady() ?: return
        activeLink = selected
        try {
            links.acquire()
            id = node.start(selected).also { check(it > 0) }
            main.post(poll)
        } catch (_: Throwable) { state.failed(token, "Node startup failed"); cleanup() }
    }
    private fun failPermission() { report("Local network permission required"); stop() }
    fun stop() {
        main.removeCallbacks(poll)
        if (watching) { watching = false; try { links.stop() } catch (_: Exception) {} }
        link = null
        state.stop()
        if (state.phase == Lifecycle.Phase.STOPPING) cleanup() else { links.release(); report("Stopped") }
    }
    private var joining = false
    private fun cleanup() {
        if (joining || state.phase != Lifecycle.Phase.STOPPING) return
        activeGeneration.set(null)
        main.removeCallbacks(poll)
        val token = state.generation
        val current = id
        id = null; joining = true
        if (current != null) try { node.cancel(current) } catch (_: Throwable) {}
        worker.execute {
            var joined = true
            try { if (current != null) node.join(current) } catch (_: Throwable) { joined = false } finally {
                main.post {
                    if (!joined) {
                        joinFailed = true
                        joining = false
                        report("Sharing shutdown failed")
                        if (closed) worker.shutdown()
                        return@post
                    }
                    links.release(); activeLink = null; joining = false; state.joined(token)
                    when (state.phase) {
                        Lifecycle.Phase.WAITING_FOR_LINK -> { report("Waiting for Wi-Fi"); maybeStart() }
                        Lifecycle.Phase.FAILED -> report("Sharing failed; retry to start")
                        else -> report("Stopped")
                    }
                    if (closed) worker.shutdown()
                }
            }
        }
    }
    fun close() { closed = true; stop(); if (!joining) worker.shutdown() }
}
