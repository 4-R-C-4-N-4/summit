package org.summit.android

import android.content.Context
import android.net.Uri
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import org.json.JSONObject
import java.io.ByteArrayInputStream

/** The API backend is intentionally unavailable until the service supplies a verified listener. */
internal class MobileAdapter(private val operations: () -> MobileOperations? = { null }) {
    fun reply(message: String): String? {
        if (message.toByteArray(Charsets.UTF_8).size > 16384) return null
        return try {
            val request = JSONObject(message)
            val id = request.opt("id")
            if (id !is Int && id !is Long) return null
            val number = (id as Number).toLong()
            if (number < 1 || number > 9007199254740991L) return null
            val operation = request.opt("operation") as? String ?: return null
            val args = request.opt("args") as? JSONObject ?: return null
            if (request.keys().asSequence().toSet() != setOf("id", "operation", "args")) return null
            val keys = args.keys().asSequence().toSet()
            fun string(name: String, max: Int) = (args.opt(name) as? String)?.let { it.isNotEmpty() && it.length <= max } == true
            val valid = when (operation) {
                "getStatus", "getPeers", "getTrust", "getTrustPending", "getFiles" -> keys.isEmpty()
                "trustPeer", "blockPeer" -> keys == setOf("publicKey") && string("publicKey", 256)
                "getMessages" -> keys == setOf("peerPublicKey") && string("peerPublicKey", 256)
                "sendMessage" -> keys == setOf("publicKey", "text") && string("publicKey", 256) && string("text", 8192)
                // File transfer awaits native picker and quota implementation.
                else -> false
            }
            if (!valid) return JSONObject().put("id", number).put("ok", false).put("error", "Unsupported request").toString()
            val backend = operations() ?: return JSONObject().put("id", number).put("ok", false).put("error", "Mobile service unavailable").toString()
            try {
                JSONObject().put("id", number).put("ok", true).put("value", backend.execute(operation, args)).toString()
            } catch (_: Exception) {
                JSONObject().put("id", number).put("ok", false).put("error", "Mobile request failed").toString()
            }
        } catch (_: Exception) { null }
    }
}

internal object MobileWebView {
    const val ORIGIN = "https://summit.invalid"
    private const val CSP = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'none'; frame-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'"
    fun exactOrigin(uri: Uri): Boolean = uri.scheme == "https" && uri.encodedAuthority == "summit.invalid"
    private fun denied() = WebResourceResponse("text/plain", "UTF-8", 403, "Forbidden", emptyMap(), ByteArrayInputStream(ByteArray(0)))

    fun install(context: Context, view: WebView, operations: () -> MobileOperations? = { null }, executor: java.util.concurrent.Executor = java.util.concurrent.Executor { it.run() }): Boolean {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return false
        view.settings.apply {
            javaScriptEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            domStorageEnabled = false
            javaScriptCanOpenWindowsAutomatically = false
            setSupportMultipleWindows(false)
            blockNetworkLoads = true
        }
        val adapter = MobileAdapter(operations)
        WebViewCompat.addWebMessageListener(view, "summitMobile", setOf(ORIGIN)) { _, message, sourceOrigin, isMainFrame, reply ->
            if (isMainFrame && exactOrigin(sourceOrigin) && message.type == WebMessageCompat.TYPE_STRING) {
                val text = message.data
                // Any operation may reach a blocking native call; never run it on the
                // thread that invoked this listener (the WebView/UI thread).
                if (text != null) executor.execute { adapter.reply(text)?.let { reply.postMessage(it) } }
            }
        }
        view.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true
            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
                val uri = request.url
                if (request.method != "GET" || !exactOrigin(uri) || uri.encodedQuery != null || uri.fragment != null) return denied()
                val path = uri.encodedPath ?: return denied()
                if (!path.matches(Regex("/[A-Za-z0-9_./-]+")) || path.split('/').any { it == ".." || it == "." }) return denied()
                if (request.isForMainFrame && path != "/index.html") return denied()
                return try {
                    val type = when (path.substringAfterLast('.', "")) {
                        "html" -> "text/html"; "js" -> "text/javascript"; "css" -> "text/css"
                        "svg" -> "image/svg+xml"; "png" -> "image/png"; "woff2" -> "font/woff2"
                        else -> return denied()
                    }
                    WebResourceResponse(type, "UTF-8", 200, "OK", mapOf("Content-Security-Policy" to CSP, "X-Content-Type-Options" to "nosniff"), context.assets.open("zenith$path"))
                } catch (_: Exception) { denied() }
            }
        }
        view.loadUrl("$ORIGIN/index.html")
        return true
    }
}
