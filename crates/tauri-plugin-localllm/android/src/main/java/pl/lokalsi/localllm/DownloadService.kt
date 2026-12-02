package pl.lokalsi.localllm

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import app.tauri.Logger

/** Texts of the notification; the page passes them in the app's language (ADR 0048). */
data class DownloadTexts(
    val title: String,
    val cancel: String,
    val channel: String,
)

/**
 * Keeps a phone model download going while the phone is locked or the app is in the
 * background (ADR 0048). The download itself runs in Rust in this process; the
 * foreground service only keeps the process awake (no freezing, partial wake lock,
 * Wi-Fi lock) and shows the ongoing notification with the percentage and "Cancel".
 * A cancel from the notification is only recorded here; Rust asks for it on every update.
 */
class DownloadService : Service() {
    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLock: WifiManager.WifiLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_CANCEL -> {
                val id = intent.getStringExtra(EXTRA_ID)
                if (id != null) {
                    synchronized(cancelled) { cancelled.add(id) }
                    Logger.info("localllm: download $id cancelled from the notification")
                }
                // The service stops when Rust sees the cancel and says the download ended.
                if (current == null) stopSelf()
            }
            else -> {
                instance = this
                val shown = current
                if (shown == null) {
                    // Started and stopped again before Android got to run it.
                    stopSelf()
                    return START_NOT_STICKY
                }
                goForeground(build(this, shown))
                acquireLocks()
            }
        }
        // After the process dies the download starts again from the app (it resumes
        // from the .part file); the service must not come back on its own.
        return START_NOT_STICKY
    }

    private fun goForeground(notification: Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    @SuppressLint("WakelockTimeout")
    private fun acquireLocks() {
        if (wakeLock == null) {
            val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "lokalomat:model-download").apply {
                setReferenceCounted(false)
                acquire(LOCK_TIMEOUT_MS)
            }
        }
        if (wifiLock == null) {
            val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            @Suppress("DEPRECATION")
            wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "lokalomat:model-download").apply {
                setReferenceCounted(false)
                acquire()
            }
        }
        Logger.info("localllm: download service in the foreground, wake and Wi-Fi locks held")
    }

    private fun releaseLocks() {
        runCatching { wakeLock?.takeIf { it.isHeld }?.release() }
        runCatching { wifiLock?.takeIf { it.isHeld }?.release() }
        wakeLock = null
        wifiLock = null
    }

    /** Android 15+: a data sync service may run 6 hours a day; past that the download pauses. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        Logger.warn("localllm: download service hit the Android time limit, pausing the download")
        current?.let { synchronized(cancelled) { cancelled.add(it.id) } }
        shutdown()
    }

    private fun shutdown() {
        releaseLocks()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            stopForeground(STOP_FOREGROUND_REMOVE)
        } else {
            @Suppress("DEPRECATION")
            stopForeground(true)
        }
        stopSelf()
    }

    override fun onDestroy() {
        releaseLocks()
        if (instance === this) instance = null
        Logger.info("localllm: download service stopped")
        super.onDestroy()
    }

    /** One running download as the notification shows it. */
    data class Shown(val id: String, val texts: DownloadTexts, val percent: Int)

    companion object {
        private const val CHANNEL_ID = "model-downloads"
        private const val NOTIFICATION_ID = 4801
        private const val ACTION_START = "pl.lokalsi.localllm.download.START"
        private const val ACTION_CANCEL = "pl.lokalsi.localllm.download.CANCEL"
        private const val EXTRA_ID = "id"

        /** The longest a download may keep the CPU awake. */
        private const val LOCK_TIMEOUT_MS = 6L * 60 * 60 * 1000

        @Volatile private var instance: DownloadService? = null
        @Volatile private var current: Shown? = null
        private val cancelled = HashSet<String>()

        /**
         * Shows or updates the notification for download `id` (starts the service on the
         * first call, which comes while the app is in front). Returns true when the user
         * pressed "Cancel" in the notification.
         */
        fun update(context: Context, id: String, texts: DownloadTexts, percent: Int): Boolean {
            val shown = Shown(id, texts, percent.coerceIn(0, 100))
            val first = current == null
            current = shown
            if (first) {
                synchronized(cancelled) { cancelled.remove(id) }
                ensureChannel(context, texts.channel)
                val intent = Intent(context, DownloadService::class.java).setAction(ACTION_START)
                ContextCompat.startForegroundService(context, intent)
                Logger.info("localllm: download service starting for $id")
            } else {
                val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
                nm.notify(NOTIFICATION_ID, build(context, shown))
            }
            return synchronized(cancelled) { cancelled.contains(id) }
        }

        /** The download ended (finished, failed or cancelled): remove the notification and stop. */
        fun stop(context: Context, id: String) {
            if (current?.id != id) return
            current = null
            synchronized(cancelled) { cancelled.remove(id) }
            val service = instance
            if (service != null) {
                service.shutdown()
            } else {
                // Not running yet: the start intent will see `current == null` and stop.
                val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
                nm.cancel(NOTIFICATION_ID)
            }
        }

        private fun ensureChannel(context: Context, name: String) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
            val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            // Low importance: no sound, no pop-up, just the progress in the shade.
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, name, NotificationManager.IMPORTANCE_LOW)
            )
        }

        private fun build(context: Context, shown: Shown): Notification {
            val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            val cancel = PendingIntent.getService(
                context,
                1,
                Intent(context, DownloadService::class.java).setAction(ACTION_CANCEL).putExtra(EXTRA_ID, shown.id),
                flags,
            )
            val open = context.packageManager.getLaunchIntentForPackage(context.packageName)?.let {
                PendingIntent.getActivity(context, 2, it, flags)
            }
            return NotificationCompat.Builder(context, CHANNEL_ID)
                .setSmallIcon(android.R.drawable.stat_sys_download)
                .setContentTitle("${shown.texts.title} – ${shown.percent}%")
                .setProgress(100, shown.percent, false)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setSilent(true)
                .setCategory(NotificationCompat.CATEGORY_PROGRESS)
                .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
                .setContentIntent(open)
                .addAction(0, shown.texts.cancel, cancel)
                .build()
        }
    }
}
