package pl.lokalsi.localllm

import android.app.Activity
import android.content.Context
import android.print.PrintAttributes
import android.print.PrintManager
import android.webkit.WebView
import android.webkit.WebViewClient

/**
 * PDF of an artifact (ADR 0049): the HTML is laid out in a WebView that is never shown
 * and handed to the system print dialog, where "Zapisz jako PDF" saves the file.
 * Scripts and network stay off: the HTML comes from the model and is untrusted.
 */
object ArtifactPrint {
    /** The WebView must live until the print dialog has read the document. */
    private var pending: WebView? = null

    fun print(activity: Activity, title: String, html: String) {
        val view = WebView(activity)
        view.settings.apply {
            javaScriptEnabled = false
            allowFileAccess = false
            allowContentAccess = false
            blockNetworkLoads = true
        }
        view.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(v: WebView, request: android.webkit.WebResourceRequest) = true

            override fun onPageFinished(v: WebView, url: String?) {
                val manager = activity.getSystemService(Context.PRINT_SERVICE) as PrintManager
                val name = title.ifBlank { "Lokalomat" }
                manager.print(
                    name,
                    v.createPrintDocumentAdapter(name),
                    PrintAttributes.Builder().setMediaSize(PrintAttributes.MediaSize.ISO_A4).build(),
                )
                pending = null
            }
        }
        pending = view
        view.loadDataWithBaseURL(null, html, "text/html", "utf-8", null)
    }
}
