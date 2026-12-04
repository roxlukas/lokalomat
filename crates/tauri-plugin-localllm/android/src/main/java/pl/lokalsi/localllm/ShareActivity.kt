package pl.lokalsi.localllm

import android.app.Activity
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.util.Base64
import app.tauri.Logger
import java.io.ByteArrayOutputStream
import kotlin.math.max

/** One item shared with the app; the page takes it with `take_shared` (ADR 0054). */
data class SharedItem(val text: String?, val image: String?)

/** The newest shared item until the page takes it (one at a time; a newer one replaces it). */
object SharedInbox {
    private var item: SharedItem? = null

    @Synchronized
    fun put(value: SharedItem) {
        item = value
    }

    @Synchronized
    fun take(): SharedItem? = item.also { item = null }
}

/**
 * "Podsumuj w lokalnym AI" in the share sheet and in the selected-text menu (ADR 0054).
 * Reads what was shared, leaves it in [SharedInbox] and opens the app; it shows nothing
 * itself. An image is read here: the permission to read the shared `Uri` ends with this
 * activity. Shared contents are never logged, only their kind and size.
 */
class ShareActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val intent = intent
        Thread {
            val item = try {
                read(intent)
            } catch (t: Throwable) {
                Logger.error("localllm: share read failed: ${t.javaClass.simpleName}")
                null
            }
            runOnUiThread {
                if (item != null) {
                    SharedInbox.put(item)
                    openApp()
                }
                finish()
            }
        }.start()
    }

    private fun read(intent: Intent): SharedItem? {
        if (intent.action == Intent.ACTION_PROCESS_TEXT) {
            val text = intent.getCharSequenceExtra(Intent.EXTRA_PROCESS_TEXT)?.toString()?.trim()
            Logger.info("localllm: shared selected text (${text?.length ?: 0} chars)")
            return text?.takeIf { it.isNotEmpty() }?.let { SharedItem(it, null) }
        }
        if (intent.action != Intent.ACTION_SEND) return null
        val type = intent.type ?: ""
        if (type.startsWith("image/")) {
            val uri = stream(intent) ?: return null
            val image = imageUri(uri)
            Logger.info("localllm: shared an image (${image.length} chars as data URI)")
            return SharedItem(intent.getStringExtra(Intent.EXTRA_TEXT)?.trim()?.takeIf { it.isNotEmpty() }, image)
        }
        val text = (intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString() ?: "").trim()
        Logger.info("localllm: shared text (${text.length} chars)")
        return text.takeIf { it.isNotEmpty() }?.let { SharedItem(it, null) }
    }

    @Suppress("DEPRECATION")
    private fun stream(intent: Intent): Uri? =
        if (Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        else intent.getParcelableExtra(Intent.EXTRA_STREAM)

    /**
     * The image as a `data:` URI, its long edge at most [MAX_EDGE] px (the page scales it
     * again to what the models take). Android 9+ turns a photo upright from its EXIF data.
     */
    private fun imageUri(uri: Uri): String {
        val bitmap = if (Build.VERSION.SDK_INT >= 28) {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(contentResolver, uri)) { decoder, info, _ ->
                val edge = max(info.size.width, info.size.height)
                if (edge > MAX_EDGE) {
                    val scale = MAX_EDGE.toFloat() / edge
                    decoder.setTargetSize((info.size.width * scale).toInt().coerceAtLeast(1), (info.size.height * scale).toInt().coerceAtLeast(1))
                }
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
        } else {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
            var sample = 1
            while (max(bounds.outWidth, bounds.outHeight) / (sample * 2) >= MAX_EDGE) sample *= 2
            val options = BitmapFactory.Options().apply { inSampleSize = sample }
            contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, options) }
                ?: throw IllegalStateException("image_unreadable")
        }
        val png = bitmap.hasAlpha()
        val out = ByteArrayOutputStream()
        bitmap.compress(if (png) Bitmap.CompressFormat.PNG else Bitmap.CompressFormat.JPEG, 90, out)
        bitmap.recycle()
        val mime = if (png) "image/png" else "image/jpeg"
        return "data:$mime;base64," + Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
    }

    /** The app's own launcher entry (free or Pro icon, whichever is on); it is single task. */
    private fun openApp() {
        val launch = packageManager.getLaunchIntentForPackage(packageName) ?: return
        launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED)
        startActivity(launch)
    }

    private companion object {
        const val MAX_EDGE = 2048
    }
}
