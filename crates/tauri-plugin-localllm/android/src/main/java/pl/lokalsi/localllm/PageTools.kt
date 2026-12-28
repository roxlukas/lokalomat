package pl.lokalsi.localllm

import app.tauri.Logger
import app.tauri.plugin.Channel
import app.tauri.plugin.JSObject
import com.google.ai.edge.litertlm.OpenApiTool
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import java.util.concurrent.atomic.AtomicInteger
import org.json.JSONObject

/**
 * Tool loop of the model on the phone (ADR 0050). The page defines the tools and runs
 * them: LiteRT-LM calls [PageTool.execute] on its own thread, the bridge sends
 * `{"toolCall": {id, name, arguments}}` on the answer's channel and waits until the page
 * answers with the `tool_result` command. The runtime then feeds the result back to the
 * model. Arguments and results never reach the log, only the tool's name.
 */
class ToolBridge(private val channel: Channel) {
    private val pending = ConcurrentHashMap<String, CompletableFuture<String>>()
    private val next = AtomicInteger()
    @Volatile private var closed = false

    fun call(name: String, arguments: String): String {
        if (closed) return error("the answer was stopped")
        val id = "t${next.incrementAndGet()}"
        val answer = CompletableFuture<String>()
        pending[id] = answer
        return try {
            Logger.info("localllm: tool call $name")
            channel.send(JSObject().apply {
                put("toolCall", JSObject().apply {
                    put("id", id)
                    put("name", name)
                    put("arguments", arguments)
                })
            })
            answer.get(TIMEOUT_S, TimeUnit.SECONDS)
        } catch (t: TimeoutException) {
            Logger.warn("localllm: tool $name did not answer in time")
            error("the tool did not answer in time")
        } catch (t: Throwable) {
            error("the tool failed")
        } finally {
            pending.remove(id)
        }
    }

    /** The page's answer to call [id]; false when nobody waits for it any more. */
    fun answer(id: String, result: String): Boolean = pending[id]?.complete(result) ?: false

    /** The answer ended or was stopped: every waiting call returns at once. */
    fun close() {
        closed = true
        pending.values.forEach { it.complete(error("the answer was stopped")) }
    }

    private fun error(message: String) = JSONObject().put("error", message).toString()

    private companion object {
        /**
         * Long enough for a picture made on the computer (ADR 0071); a stuck page never
         * blocks the model for good, and stopping the answer releases the call at once.
         */
        const val TIMEOUT_S = 900L
    }
}

/** One tool the page described: `spec` is its OpenAPI-style JSON (name, description, parameters). */
class PageTool(private val spec: String, private val bridge: ToolBridge) : OpenApiTool {
    private val name = runCatching { JSONObject(spec).getString("name") }.getOrDefault("tool")

    override fun getToolDescriptionJsonString(): String = spec

    override fun execute(paramsJsonString: String): String = bridge.call(name, paramsJsonString)
}
