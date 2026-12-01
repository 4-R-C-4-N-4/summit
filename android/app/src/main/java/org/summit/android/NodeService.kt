package org.summit.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.Binder

class NodeService : Service() {
    private lateinit var controller: NodeController
    private var stopping = false
    private val mobileExecutor = java.util.concurrent.Executors.newCachedThreadPool()
    private val mobileOps: NodeOps by lazy { NativeNodeOps({ controller.currentGeneration() }, mobileExecutor) }
    private val mobileOperations: MobileOperations by lazy { RoutedMobileOperations(NativeApiTransport(mobileOps)) }

    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "Sharing", NotificationManager.IMPORTANCE_LOW))
        controller = NodeController(WifiLinks(this), NativeNode(this), {
            Build.VERSION.SDK_INT < 37 || checkSelfPermission("android.permission.ACCESS_LOCAL_NETWORK") == PackageManager.PERMISSION_GRANTED
        }) { status ->
            getSystemService(NotificationManager::class.java).notify(1, notification(status))
            if (stopping && status == "Stopped") {
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
            }
        }
    }

    private fun notification(status: String): Notification {
        val stop = PendingIntent.getService(this, 0, Intent(this, NodeService::class.java).setAction(STOP), PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, CHANNEL).setSmallIcon(android.R.drawable.stat_sys_upload)
            .setContentTitle("Summit").setContentText(status).setOngoing(true)
            .addAction(Notification.Action.Builder(null, "Stop", stop).build()).build()
    }

    internal inner class LocalBinder : Binder() {
        fun operations(): MobileOperations? = if (controller.currentGeneration() != null) mobileOperations else null
        fun executor(): java.util.concurrent.Executor = mobileExecutor
    }
    private val binder = LocalBinder()
    override fun onBind(intent: Intent?): IBinder = binder
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            START -> if (!stopping) {
                val notification = notification("Starting")
                if (Build.VERSION.SDK_INT >= 29) startForeground(1, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
                else startForeground(1, notification)
                controller.start()
            }
            STOP -> { stopping = true; controller.stop() }
            else -> stopSelf(startId)
        }
        return START_NOT_STICKY
    }
    override fun onDestroy() { controller.close(); mobileExecutor.shutdown(); super.onDestroy() }

    companion object {
        const val START = "org.summit.android.START"
        const val STOP = "org.summit.android.STOP"
        private const val CHANNEL = "summit_sharing"
    }
}
