package pl.lokalsi.localllm

import android.annotation.SuppressLint
import android.annotation.TargetApi
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Process
import android.text.TextUtils
import android.view.Gravity
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.ImageButton
import android.widget.LinearLayout
import android.widget.TextView
import java.io.ByteArrayInputStream
import java.io.File

/**
 * Runs one HTML artifact with its scripts (ADR 0073). The code comes from a model and
 * counts as hostile, so nothing of the app is within its reach:
 * - a process of its own (`:artifact`), to which Android denies the network (manifest);
 * - a plain WebView without any bridge: Tauri's is in every frame of the app's WebView;
 * - its own data folder, and a page without an origin (`sandbox` in the policy).
 *
 * A script that hangs blocks only its renderer. The bar with ✕ is native, so closing always
 * works, and closing ends the process.
 */
class ArtifactPlayActivity : Activity() {
    private var web: WebView? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val file = intent.getStringExtra(EXTRA_FILE)?.let(::File)
        val html = try {
            file?.readBytes()
        } catch (_: java.io.IOException) {
            null // Android restarted the activity; the page was for one viewing.
        }
        file?.delete()
        if (!supported || html == null) return fail()
        try {
            show(intent.getStringExtra(EXTRA_TITLE) ?: "", html)
        } catch (t: Throwable) {
            // E.g. no WebView on this device, or it is being updated.
            android.util.Log.e(TAG, "cannot show: ${t.javaClass.simpleName}")
            fail()
        }
    }

    private fun fail() {
        setResult(RESULT_FAILED)
        finish()
    }

    @TargetApi(Build.VERSION_CODES.R)
    private fun show(title: String, html: ByteArray) {
        if (!separated) {
            WebView.setDataDirectorySuffix("artifact")
            separated = true
        }
        val view = WebView(this)
        web = view
        seal(view, html)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(getColor(R.color.localllm_player_bar))
            addView(bar(title), LinearLayout.LayoutParams(MATCH_PARENT, dp(48)))
            addView(view, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
            setOnApplyWindowInsetsListener { v, insets ->
                val edge = insets.getInsets(
                    WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime(),
                )
                v.setPadding(edge.left, edge.top, edge.right, edge.bottom)
                WindowInsets.CONSUMED
            }
        }
        window.setDecorFitsSystemWindows(false)
        setContentView(root)
        if (resources.getBoolean(R.bool.localllm_player_light)) {
            val light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
                WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
            window.insetsController?.setSystemBarsAppearance(light, light)
        }
        view.loadUrl(PAGE)
        view.requestFocus()
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun seal(view: WebView, html: ByteArray) {
        view.settings.apply {
            javaScriptEnabled = true
            blockNetworkLoads = true
            allowFileAccess = false
            allowContentAccess = false
            domStorageEnabled = false
            setGeolocationEnabled(false)
            javaScriptCanOpenWindowsAutomatically = false
            // With it on, a pop-up asks the WebChromeClient, which says no; off, it would
            // open in this view.
            setSupportMultipleWindows(true)
            useWideViewPort = true
            loadWithOverviewMode = true
        }
        // No WebChromeClient, download or file listener: permissions, pop-ups, dialogs,
        // file pickers and downloads are refused.
        view.webViewClient = object : WebViewClient() {
            // Runs on a WebView thread for every request, so nothing is ever loaded.
            override fun shouldInterceptRequest(v: WebView, request: WebResourceRequest): WebResourceResponse {
                val page = request.isForMainFrame && request.url.toString() == PAGE
                val body = if (page) html else ByteArray(0)
                return WebResourceResponse("text/html", "utf-8", ByteArrayInputStream(body)).apply {
                    if (!page) setStatusCodeAndReasonPhrase(404, "Not Found")
                    responseHeaders = mapOf(
                        "Content-Security-Policy" to CSP,
                        "Referrer-Policy" to "no-referrer",
                        "X-Content-Type-Options" to "nosniff",
                        "Cache-Control" to "no-store",
                    )
                }
            }

            /** The page may reload itself ("play again"), nothing else; also no `intent:` or `tel:`. */
            override fun shouldOverrideUrlLoading(v: WebView, request: WebResourceRequest): Boolean =
                request.url.toString().substringBefore('#') != PAGE

            override fun onRenderProcessGone(v: WebView, detail: RenderProcessGoneDetail): Boolean {
                fail()
                return true
            }
        }
    }

    /** Native, so the page can neither cover nor imitate it away. */
    private fun bar(title: String): LinearLayout = LinearLayout(this).apply {
        gravity = Gravity.CENTER_VERTICAL
        addView(
            TextView(context).apply {
                text = title.filterNot(::hidden).take(MAX_TITLE)
                setTextColor(getColor(R.color.localllm_player_text))
                textSize = 16f
                isSingleLine = true
                ellipsize = TextUtils.TruncateAt.END
                setPadding(dp(16), 0, dp(8), 0)
            },
            LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
        )
        addView(
            ImageButton(context).apply {
                setImageResource(R.drawable.localllm_close)
                background = null
                contentDescription = getString(R.string.localllm_close)
                setOnClickListener { finish() }
            },
            LinearLayout.LayoutParams(dp(48), dp(48)),
        )
    }

    /** Control and direction characters could disguise the title; the same ones as on the computer. */
    private fun hidden(c: Char): Boolean =
        c.isISOControl() || c in '\u200b'..'\u200f' || c in '\u2028'..'\u202e' || c in '\u2066'..'\u2069'

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    override fun onPause() {
        super.onPause()
        web?.onPause()
        web?.pauseTimers()
    }

    override fun onResume() {
        super.onResume()
        web?.resumeTimers()
        web?.onResume()
    }

    override fun onDestroy() {
        super.onDestroy()
        web?.destroy()
        web = null
        // Nothing of the page may stay behind, also not a script that hangs.
        if (isFinishing) Process.killProcess(Process.myPid())
    }

    companion object {
        /** The page could not be shown. */
        const val RESULT_FAILED = RESULT_FIRST_USER

        /** Below Android 11 the system cannot deny one process the network. */
        val supported: Boolean get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R

        private const val TAG = "ArtifactPlay"
        private const val EXTRA_TITLE = "title"
        private const val EXTRA_FILE = "file"
        private const val MAX_TITLE = 120

        /** Never reaches the network: `.invalid` does not exist and [seal] answers it. */
        private const val PAGE = "https://artifact.invalid/"

        /** The same policy as on the computer (crates/artifact-player); a test compares them. */
        private const val CSP = "default-src 'none'; script-src 'unsafe-inline'; " +
            "style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'; " +
            "frame-ancestors 'none'; webrtc 'block'; sandbox allow-scripts"

        private var separated = false

        /** The page goes through a private file: an intent has room for less than a big page. */
        fun intent(context: Context, title: String, html: String): Intent {
            val file = File.createTempFile("artifact", ".html", context.cacheDir)
            file.writeText(html)
            return Intent(context, ArtifactPlayActivity::class.java)
                .putExtra(EXTRA_TITLE, title)
                .putExtra(EXTRA_FILE, file.path)
        }
    }
}
