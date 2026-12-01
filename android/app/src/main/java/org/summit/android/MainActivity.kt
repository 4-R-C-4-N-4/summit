package org.summit.android

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.ComponentName
import android.content.Context
import android.content.ServiceConnection
import android.os.IBinder
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import android.webkit.WebView

class MainActivity : Activity() {
    private val localNetwork = "android.permission.ACCESS_LOCAL_NETWORK"
    private var pendingStart = false
    private var service: NodeService.LocalBinder? = null
    private var bound = false
    private val connection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName, binder: IBinder) { service = binder as? NodeService.LocalBinder }
        override fun onServiceDisconnected(name: ComponentName) { service = null }
        override fun onBindingDied(name: ComponentName) { service = null }
        override fun onNullBinding(name: ComponentName) { service = null }
    }
    override fun onStart() {
        super.onStart()
        bound = bindService(Intent(this, NodeService::class.java), connection, Context.BIND_AUTO_CREATE)
    }
    override fun onStop() {
        service = null
        if (bound) unbindService(connection)
        bound = false
        super.onStop()
    }
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        pendingStart = savedInstanceState?.getBoolean("pendingStart") ?: false
        val layout = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(24, 24, 24, 24) }
        val status = TextView(this).apply { text = "Summit sharing controls" }
        layout.addView(status)
        layout.addView(Button(this).apply { text = "Start sharing"; setOnClickListener { requestStart() } })
        layout.addView(Button(this).apply { text = "Stop sharing"; setOnClickListener { pendingStart = false; startService(Intent(this@MainActivity, NodeService::class.java).setAction(NodeService.STOP)) } })
        layout.addView(Button(this).apply { text = "App settings"; setOnClickListener { startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName"))) } })
        val webView = WebView(this)
        if (MobileWebView.install(this, webView, { service?.operations() }, { task -> service?.executor()?.execute(task) ?: task.run() })) {
            layout.addView(webView, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        } else {
            webView.destroy()
            layout.addView(TextView(this).apply { text = "The web interface is unavailable on this device. Use the sharing controls above." })
        }
        setContentView(layout)
    }
    override fun onSaveInstanceState(outState: Bundle) { outState.putBoolean("pendingStart", pendingStart); super.onSaveInstanceState(outState) }
    private fun requestStart() {
        pendingStart = true
        if (Build.VERSION.SDK_INT >= 37 && checkSelfPermission(localNetwork) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(localNetwork), 1); return
        }
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 2); return
        }
        startNode()
    }
    private fun startNode() {
        if (!pendingStart) return
        pendingStart = false
        startForegroundService(Intent(this, NodeService::class.java).setAction(NodeService.START))
    }
    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (!pendingStart) return
        if (requestCode == 1) {
            if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) requestStart() else pendingStart = false
        } else if (requestCode == 2) startNode() // Notification denial does not prevent in-app Stop.
    }
}
