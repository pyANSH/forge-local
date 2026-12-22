package app.forge.phone

import android.Manifest
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }

  override fun onWebViewCreate(webView: WebView) {
    webView.addJavascriptInterface(this, "ForgePhone")
  }

  /** Dark symbols in the status bar when the page has a light look. */
  @JavascriptInterface
  fun lightBars(light: Boolean) = runOnUiThread {
    WindowCompat.getInsetsController(window, window.decorView).run {
      isAppearanceLightStatusBars = light
      isAppearanceLightNavigationBars = light
    }
  }

  /** Called by the page just before it opens a project's app in the browser. */
  @JavascriptInterface
  fun stayConnected() = runOnUiThread {
    if (Build.VERSION.SDK_INT >= 33) requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
    ContextCompat.startForegroundService(this, Intent(this, StayConnected::class.java))
  }
}
