package com.tinyhlds

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

/**
 * A foreground service that runs one server while it lives.
 *
 * Start it with [startIntent] through `Context.startForegroundService`. The config is the
 * JSON of include/tinyhlds.h; its `game` is a folder the app has filled with game data.
 * Send console lines with [commandIntent] and stop it with [stopIntent] or `stopService`.
 * Server output goes to logcat under the tag `tinyhlds`.
 */
class TinyHldsService : Service() {

    /** Start, command and stop run here, in order, off the main thread: a map load takes a while. */
    private val worker: ExecutorService = Executors.newSingleThreadExecutor()
    private var server: TinyHlds? = null // touched only on worker

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Every start through startForegroundService must reach startForeground.
        startInForeground()
        when (intent?.action) {
            ACTION_STOP -> stopSelf()
            ACTION_COMMAND -> {
                val cmd = intent.getStringExtra(EXTRA_COMMAND)
                if (cmd != null) worker.execute { server?.command(cmd) }
            }
            else -> {
                val config = intent?.getStringExtra(EXTRA_CONFIG)
                if (config == null) {
                    Log.e(TAG, "no $EXTRA_CONFIG in the start intent")
                    stopSelf()
                } else {
                    worker.execute { startServer(config) }
                }
            }
        }
        return START_NOT_STICKY
    }

    private fun startServer(config: String) {
        if (server != null) {
            Log.i(TAG, "already running; the new config is ignored")
            return
        }
        server = try {
            TinyHlds.start(config) { level, msg ->
                if (level == TinyHlds.LOG_ERROR) Log.e(TAG, msg) else Log.i(TAG, msg)
            }
        } catch (e: IllegalArgumentException) {
            Log.e(TAG, "cannot start: ${e.message}")
            stopSelf()
            null
        }
    }

    override fun onDestroy() {
        worker.execute {
            server?.stop()
            server = null
        }
        worker.shutdown()
        super.onDestroy()
    }

    private fun startInForeground() {
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL_ID, "Game server", NotificationManager.IMPORTANCE_LOW)
        )
        val notification = Notification.Builder(this, CHANNEL_ID)
            .setContentTitle("tinyhlds")
            .setContentText("Game server running")
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setOngoing(true)
            .build()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    companion object {
        const val ACTION_START = "com.tinyhlds.action.START"
        const val ACTION_COMMAND = "com.tinyhlds.action.COMMAND"
        const val ACTION_STOP = "com.tinyhlds.action.STOP"
        const val EXTRA_CONFIG = "com.tinyhlds.extra.CONFIG"
        const val EXTRA_COMMAND = "com.tinyhlds.extra.COMMAND"

        private const val TAG = "tinyhlds"
        private const val CHANNEL_ID = "tinyhlds"
        private const val NOTIFICATION_ID = 27015

        /** An intent that starts the server with `configJson`. */
        @JvmStatic
        fun startIntent(context: Context, configJson: String): Intent =
            Intent(context, TinyHldsService::class.java)
                .setAction(ACTION_START)
                .putExtra(EXTRA_CONFIG, configJson)

        /** An intent that sends one console line to the running server. */
        @JvmStatic
        fun commandIntent(context: Context, cmd: String): Intent =
            Intent(context, TinyHldsService::class.java)
                .setAction(ACTION_COMMAND)
                .putExtra(EXTRA_COMMAND, cmd)

        /** An intent that stops the server and the service. */
        @JvmStatic
        fun stopIntent(context: Context): Intent =
            Intent(context, TinyHldsService::class.java).setAction(ACTION_STOP)
    }
}
