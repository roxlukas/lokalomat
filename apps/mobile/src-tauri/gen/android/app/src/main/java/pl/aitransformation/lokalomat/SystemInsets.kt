package pl.aitransformation.lokalomat

import android.webkit.WebView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.webkit.ScriptHandler
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import kotlin.math.ceil

/**
 * The app is drawn edge to edge (always on Android 15+), but the WebView
 * reports no `env(safe-area-inset-*)` to CSS. Hand the system bar and camera
 * cut-out insets to the page as `--inset-top/right/bottom/left` (CSS px) on
 * `<html>` instead; `ui/src/styles/mobile.css` turns them into `--safe-*`
 * (ADR 0055). The keyboard is left to the WebView itself.
 */
internal class SystemInsets(private val webView: WebView) {
  private var documentStart: ScriptHandler? = null
  private var last: String? = null

  fun attach() {
    ViewCompat.setOnApplyWindowInsetsListener(webView) { view, insets ->
      publish(
        insets.getInsets(
          WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout(),
        ),
      )
      // Keep the WebView's own handling (keyboard, newer safe-area support).
      ViewCompat.onApplyWindowInsets(view, insets)
    }
    ViewCompat.requestApplyInsets(webView)
  }

  private fun publish(bars: androidx.core.graphics.Insets) {
    val density = webView.resources.displayMetrics.density
    fun css(px: Int): Int = ceil(px / density).toInt()
    val json =
      "{\"top\":${css(bars.top)},\"right\":${css(bars.right)}," +
        "\"bottom\":${css(bars.bottom)},\"left\":${css(bars.left)}}"
    if (json == last) return
    last = json
    Logger.debug(TAG, "system insets (CSS px): $json")

    val script =
      "(function(i){window.__lokalomatInsets=i;var d=document.documentElement;" +
        "if(d){for(var k in i){d.style.setProperty('--inset-'+k,i[k]+'px');}}})($json);"
    // Every page load (reload, navigation) gets the latest values before its own scripts...
    if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
      documentStart?.remove()
      documentStart = WebViewCompat.addDocumentStartJavaScript(webView, script, setOf("*"))
    }
    // ...and the page already open gets them now (rotation, cut-out side change).
    webView.evaluateJavascript(script, null)
  }

  private companion object {
    const val TAG = "SystemInsets"
  }
}
