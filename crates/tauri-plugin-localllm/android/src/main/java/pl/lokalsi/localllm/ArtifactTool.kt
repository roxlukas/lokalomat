package pl.lokalsi.localllm

import app.tauri.Logger
import app.tauri.plugin.Channel
import app.tauri.plugin.JSObject
import com.google.ai.edge.litertlm.OpenApiTool
import org.json.JSONObject

/**
 * `artifact_create(title, type, content)` (ADR 0049): the model makes a document, the page
 * shows it as a chip in the answer and opens it on the full screen. Nothing is written to
 * disk here; the page keeps the artifact with the chat. The texts never reach the log.
 */
class ArtifactTool(private val channel: Channel) : OpenApiTool {
    override fun getToolDescriptionJsonString(): String = DESCRIPTION

    override fun execute(paramsJsonString: String): String {
        val result = JSONObject()
        try {
            val p = JSONObject(paramsJsonString)
            val title = p.optString("title").trim().take(MAX_TITLE)
            val type = when (p.optString("type").trim().lowercase()) {
                "html", "htm" -> "html"
                "md", "markdown" -> "md"
                else -> null
            }
            val content = p.optString("content")
            when {
                title.isEmpty() -> result.put("error", "title is empty")
                type == null -> result.put("error", "type must be \"html\" or \"md\"")
                content.isBlank() -> result.put("error", "content is empty")
                content.length > MAX_CONTENT -> result.put("error", "content is longer than $MAX_CONTENT characters")
                else -> {
                    channel.send(JSObject().apply {
                        put("artifact", JSObject().apply {
                            put("title", title)
                            put("type", type)
                            put("content", content)
                        })
                    })
                    Logger.info("localllm: artifact_create $type, ${content.length} chars")
                    result.put("status", "created")
                    result.put("note", "The user sees the artifact as a card in your answer. Do not repeat its content.")
                }
            }
        } catch (t: Throwable) {
            Logger.warn("localllm: artifact_create bad arguments: ${t.javaClass.simpleName}")
            result.put("error", "arguments must be a JSON object with title, type and content")
        }
        return result.toString()
    }

    private companion object {
        const val MAX_TITLE = 120
        const val MAX_CONTENT = 200_000

        val DESCRIPTION = JSONObject()
            .put("name", "artifact_create")
            .put(
                "description",
                "Create a document the user can open, read and download: an HTML page or a Markdown " +
                    "document. Use it when the user asks for a page, document, report, letter, note, " +
                    "table or code file longer than a few lines. Do not paste the content in the answer.",
            )
            .put(
                "parameters",
                JSONObject()
                    .put("type", "object")
                    .put(
                        "properties",
                        JSONObject()
                            .put("title", JSONObject().put("type", "string").put("description", "Short title of the document"))
                            .put(
                                "type",
                                JSONObject()
                                    .put("type", "string")
                                    .put("enum", org.json.JSONArray().put("html").put("md"))
                                    .put("description", "\"html\" for a complete HTML page, \"md\" for Markdown"),
                            )
                            .put("content", JSONObject().put("type", "string").put("description", "The whole document")),
                    )
                    .put("required", org.json.JSONArray().put("title").put("type").put("content")),
            )
            .toString()
    }
}
