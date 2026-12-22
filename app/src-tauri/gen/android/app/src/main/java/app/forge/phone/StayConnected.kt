package app.forge.phone

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat

/**
 * Android pauses an app seconds after another one covers it. The browser reaches the project through this app, so it has
 * to keep running while pages are open. Ends with the Stop button, or when Forge is swiped away.
 */
class StayConnected : Service() {
  override fun onBind(intent: Intent?) = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    if (intent?.action == "stop") {
      stopSelf()
      return START_NOT_STICKY
    }
    getSystemService(NotificationManager::class.java)
      .createNotificationChannel(NotificationChannel("connected", "Connected", NotificationManager.IMPORTANCE_LOW))
    val show = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
    val stop = PendingIntent.getService(this, 1, Intent(this, StayConnected::class.java).setAction("stop"), PendingIntent.FLAG_IMMUTABLE)
    val notification = NotificationCompat.Builder(this, "connected")
      .setSmallIcon(android.R.drawable.stat_sys_upload_done)
      .setContentTitle("Connected to your computer")
      .setContentText("Your browser can open the project's pages.")
      .setContentIntent(show)
      .addAction(0, "Stop", stop)
      .setOngoing(true)
      .build()
    val type = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
    ServiceCompat.startForeground(this, 1, notification, type)
    return START_NOT_STICKY
  }

  override fun onTaskRemoved(rootIntent: Intent?) = stopSelf()
}
