package pl.lokalsi.localllm

import android.Manifest
import android.app.Activity
import android.app.ActivityManager
import android.content.Context
import android.os.Debug
import android.os.SystemClock
import android.util.Base64
import androidx.activity.result.ActivityResult
import app.tauri.Logger
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.ai.edge.litertlm.Backend
import com.google.ai.edge.litertlm.Conversation
import com.google.ai.edge.litertlm.ConversationConfig
import com.google.ai.edge.litertlm.Content
import com.google.ai.edge.litertlm.Contents
import com.google.ai.edge.litertlm.Engine
import com.google.ai.edge.litertlm.EngineConfig
import com.google.ai.edge.litertlm.ExperimentalApi
import com.google.ai.edge.litertlm.ExperimentalFlags
import com.google.ai.edge.litertlm.LlmCapability
import com.google.ai.edge.litertlm.Message
import com.google.ai.edge.litertlm.ModelInfo
import com.google.ai.edge.litertlm.NoRepeatNgramConfig
import com.google.ai.edge.litertlm.RepetitionPenaltyConfig
import com.google.ai.edge.litertlm.ResponseFormat
import com.google.ai.edge.litertlm.SamplerConfig
import com.google.ai.edge.litertlm.SamplerParameters
import com.google.ai.edge.litertlm.SpeculativeDecodingConfig
import com.google.ai.edge.litertlm.SpeculativeDecodingMode
import com.google.ai.edge.litertlm.SuppressTokensConfig
import com.google.ai.edge.litertlm.ThinkingConfig
import com.google.ai.edge.litertlm.tool
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.launch

@InvokeArg
class LoadArgs {
    lateinit var path: String

    /** "cpu" (default) or "gpu" */
    var backend: String = "cpu"

    /** CPU threads; null = the runtime's choice. */
    var threads: Int? = null

    /** Context window in tokens; null = the model's own. */
    var contextTokens: Int? = null

    /** Load the model's image part too (ADR 0054); the catalog says which models have one. */
    var vision: Boolean = false
}

/** One update of the download notification, sent by the Rust side (ADR 0048). */
@InvokeArg
class DownloadNoticeArgs {
    lateinit var id: String
    lateinit var title: String
    lateinit var cancel: String
    lateinit var channel: String
    var percent: Int = 0
}

@InvokeArg
class DownloadStopArgs {
    lateinit var id: String
}

@InvokeArg
class HistoryItem {
    /** "user" or "assistant" */
    lateinit var role: String
    lateinit var content: String

    /** Images of a user turn as `data:image/…;base64,…` (ADR 0054). */
    var images: Array<String> = emptyArray()
}

@InvokeArg
class GenerateArgs {
    lateinit var prompt: String
    var system: String? = null

    /** Images that go with [prompt], as `data:` URIs (ADR 0054). */
    var images: Array<String> = emptyArray()

    /** Earlier turns of this chat; the plugin keeps no conversation between calls. */
    var history: Array<HistoryItem> = emptyArray()
    var params: GenerateParams? = null

    /**
     * Tools the model may call (ADR 0050): each one's JSON description (name, description,
     * parameters). The page runs them; see [ToolBridge].
     */
    var tools: Array<String> = emptyArray()
    lateinit var onEvent: Channel
}

/** The page's result of one tool call (ADR 0050). */
@InvokeArg
class ToolResultArgs {
    lateinit var id: String
    lateinit var result: String
}

/** "Zapisz jako PDF": the artifact as an HTML page for the system print dialog (ADR 0049). */
@InvokeArg
class PrintArgs {
    lateinit var title: String
    lateinit var html: String
}

/** "Uruchom": a page with scripts for the sealed player (ADR 0073). */
@InvokeArg
class RunArtifactArgs {
    lateinit var title: String
    lateinit var html: String
}

/**
 * Inspector values for one answer (ADR 0047); every null keeps the model's own default.
 * The page clamps the ranges; LiteRT-LM checks them again and rejects bad ones.
 */
@InvokeArg
class GenerateParams {
    var temperature: Double? = null
    var topK: Int? = null
    var topP: Double? = null
    var seed: Int? = null
    var maxOutputTokens: Int? = null
    var repetitionPenalty: Float? = null
    var presencePenalty: Float? = null
    var frequencyPenalty: Float? = null
    var penaltyWindow: Int? = null
    var noRepeatNgram: Int? = null
    var ngramWindow: Int? = null
    var suppressTokens: Array<Int>? = null

    /** "on", "off" or null (the model decides). */
    var thinking: String? = null
    var thinkingBudget: Int? = null

    /** JSON schema the answer must follow. */
    var jsonSchema: String? = null

    /** "off", "on", "adaptive" or null. */
    var speculative: String? = null
    var speculativeLenience: Float? = null
    var chatTemplate: String? = null
}

/** What the loaded model file says about itself. */
private class LoadedModel(
    val defaults: SamplerParameters?,
    val thinking: Boolean,
    val speculative: Boolean,
    val maxContext: Int?,
)

/**
 * On-phone chat model (spike, docs/plans/android-local-chat.md).
 * Events on the channel: {"token": "..."} … then {"done": true, ...numbers},
 * {"cancelled": true} or {"error": "..."}.
 * Prompt and answer texts are never written to the log.
 */
@OptIn(ExperimentalApi::class)
@TauriPlugin(
    // Android 13+: the download notification needs the user's yes (ADR 0048);
    // the page asks through `request_permissions` before a download.
    permissions = [Permission(strings = [Manifest.permission.POST_NOTIFICATIONS], alias = "notifications")]
)
class LocalLlmPlugin(private val activity: Activity) : Plugin(activity) {
    init {
        // Token counts and speeds for the stats panel under the chat (getBenchmarkInfo).
        ExperimentalFlags.enableBenchmark = true
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    @Volatile private var engine: Engine? = null
    @Volatile private var job: Job? = null
    private var backendName = "cpu"
    @Volatile private var loaded: LoadedModel? = null

    /** Where the loaded model reads images: "gpu", "cpu" or null (text only). */
    @Volatile private var visionName: String? = null

    /** Load, unload and destroy run one at a time, so one never closes an engine another just made. */
    private val lifecycle = Mutex()

    /**
     * Stops a running answer and only then closes the engine: cancelling the coroutine
     * alone does not stop the native call, and closing the engine under it can crash.
     */
    private suspend fun stopAndClose() {
        val running = job
        job = null
        stopNative()
        // The native call ends on cancelProcess; the limit only keeps a stuck one from blocking load forever.
        withTimeoutOrNull(8000) { running?.cancelAndJoin() }
        val old = engine
        engine = null
        loaded = null
        visionName = null
        old?.close()
    }

    /** The conversation that is answering now; cancelling the coroutine alone does not stop it. */
    @Volatile private var active: Conversation? = null

    /** Tool calls of the running answer wait here for the page (ADR 0050). */
    @Volatile private var bridge: ToolBridge? = null

    private fun stopNative() {
        // A tool call waiting for the page would hold the native call; let it go first.
        bridge?.close()
        runCatching { active?.cancelProcess() }
    }

    private fun pssMb(): Long {
        val dbg = Debug.MemoryInfo()
        Debug.getMemoryInfo(dbg)
        return dbg.totalPss / 1024L
    }

    private fun memory(): JSObject {
        val am = activity.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        val info = ActivityManager.MemoryInfo()
        am.getMemoryInfo(info)
        return JSObject().apply {
            put("totalMb", info.totalMem / 1048576)
            put("availMb", info.availMem / 1048576)
            put("lowMemory", info.lowMemory)
            put("pssMb", pssMb())
        }
    }

    /** Defaults and abilities stored in the model file; nothing when the file does not say. */
    private fun describe(path: String): LoadedModel = try {
        ModelInfo.from(path).use { info ->
            val llm = info as? LlmCapability
            LoadedModel(
                defaults = runCatching { llm?.defaultSamplerParams() }.getOrNull(),
                thinking = runCatching { llm?.supportsThinking() }.getOrNull() ?: false,
                speculative = runCatching { llm?.hasSpeculativeDecodingSupport() }.getOrNull() ?: false,
                maxContext = runCatching { info.maxContextTokens() }.getOrNull()?.takeIf { it > 0 },
            )
        }
    } catch (t: Throwable) {
        Logger.warn("localllm: model info unavailable: ${t.javaClass.simpleName}")
        LoadedModel(null, thinking = false, speculative = false, maxContext = null)
    }

    /**
     * LiteRT-LM takes top-k, top-p and temperature together: a value left on Auto
     * comes from the model file, then from llama.cpp's usual default. The file stores 0
     * for a value it does not set (Gemma 4 E2B sets none), so 0 is not taken as a default.
     */
    private fun sampler(p: GenerateParams?, model: LoadedModel?): SamplerConfig? {
        if (p == null || (p.temperature == null && p.topK == null && p.topP == null && p.seed == null)) return null
        val d = model?.defaults
        return SamplerConfig(
            topK = p.topK ?: d?.topK?.takeIf { it > 0 } ?: 40,
            topP = p.topP ?: d?.topP?.toDouble()?.takeIf { it > 0 && it <= 1 } ?: 0.95,
            temperature = p.temperature ?: d?.temperature?.toDouble()?.takeIf { it > 0 } ?: 0.8,
            seed = p.seed ?: 0,
        )
    }

    /** Only for a model that can reason; other models would reject it. */
    private fun thinkingConfig(p: GenerateParams?, model: LoadedModel?): ThinkingConfig? {
        if (p == null || model?.thinking != true) return null
        return when {
            p.thinking == "off" -> ThinkingConfig(enableThinking = false)
            p.thinking == "on" || p.thinkingBudget != null -> ThinkingConfig(true, p.thinkingBudget ?: -1)
            else -> null
        }
    }

    /** Only for a model file built with a draft head. */
    private fun speculativeConfig(p: GenerateParams?, model: LoadedModel?): SpeculativeDecodingConfig? {
        if (p == null || model?.speculative != true) return null
        val mode = when (p.speculative) {
            "off" -> SpeculativeDecodingMode.OFF
            "on" -> SpeculativeDecodingMode.ON
            "adaptive" -> SpeculativeDecodingMode.ADAPTIVE
            else -> null
        }
        if (mode == null && p.speculativeLenience == null) return null
        return SpeculativeDecodingConfig(mode, p.speculativeLenience)
    }

    /** Speeds and token counts of the last answer; nothing when the runtime does not report them. */
    private fun benchmark(c: Conversation): JSObject? = runCatching {
        val b = c.getBenchmarkInfo()
        JSObject().apply {
            put("prefillTokens", b.lastPrefillTokenCount)
            put("decodeTokens", b.lastDecodeTokenCount)
            put("prefillTps", b.lastPrefillTokensPerSecond)
            put("decodeTps", b.lastDecodeTokensPerSecond)
            put("ttftS", b.timeToFirstTokenInSecond)
            put("maxTokens", b.maxNumTokens)
            runCatching { c.getTokenCount() }.getOrNull()?.let { put("contextTokens", it) }
        }
    }.onFailure { Logger.warn("localllm: no benchmark info: ${it.javaClass.simpleName}") }.getOrNull()

    private fun engineConfig(args: LoadArgs, vision: Backend?) = EngineConfig(
        modelPath = args.path,
        backend = if (args.backend == "gpu") Backend.GPU() else Backend.CPU(threadCount = args.threads),
        visionBackend = vision,
        maxNumTokens = args.contextTokens,
        cacheDir = activity.cacheDir.path,
    )

    /**
     * Starts the engine. A model with images tries its image part on the GPU, then on the
     * CPU; if neither starts, the model still loads for text. Returns where images run.
     */
    private fun open(args: LoadArgs): Pair<Engine, String?> {
        if (args.vision) {
            for ((name, backend) in listOf("gpu" to { Backend.GPU() }, "cpu" to { Backend.CPU(threadCount = args.threads) })) {
                val e = Engine(engineConfig(args, backend()))
                try {
                    e.initialize()
                    return e to name
                } catch (t: Throwable) {
                    Logger.warn("localllm: images on $name unavailable: ${t.javaClass.simpleName}")
                    runCatching { e.close() }
                }
            }
        }
        val e = Engine(engineConfig(args, null))
        e.initialize()
        return e to null
    }

    /** A `data:image/…;base64,…` URI as an image for the model. */
    private fun image(uri: String): Content {
        val data = uri.substringAfter(";base64,", "")
        require(uri.startsWith("data:image/") && data.isNotEmpty()) { "image_unsupported" }
        return Content.ImageBytes(Base64.decode(data, Base64.DEFAULT))
    }

    /** Text with its images (images first, as the model expects). */
    private fun withImages(text: String, images: Array<String>): Contents =
        Contents.of(images.map { image(it) } + Content.Text(text))

    @Command
    fun status(invoke: Invoke) {
        invoke.resolve(JSObject().apply {
            put("loaded", engine != null)
            put("backend", backendName)
            put("vision", visionName)
            put("memory", memory())
        })
    }

    @Command
    fun load(invoke: Invoke) {
        val args = invoke.parseArgs(LoadArgs::class.java)
        scope.launch {
            lifecycle.withLock {
            try {
                stopAndClose()
                val started = SystemClock.elapsedRealtime()
                val (e, vision) = open(args)
                val model = describe(args.path)
                engine = e
                loaded = model
                backendName = args.backend
                visionName = vision
                val ms = SystemClock.elapsedRealtime() - started
                Logger.info(
                    "localllm: loaded in $ms ms, backend ${args.backend}, threads ${args.threads ?: "auto"}, " +
                        "context ${args.contextTokens ?: "auto"}, images ${vision ?: "off"}"
                )
                invoke.resolve(JSObject().apply {
                    put("loadMs", ms)
                    put("memory", memory())
                    put("model", JSObject().apply {
                        // The file stores 0 for a value it does not set.
                        model.defaults?.let {
                            if (it.temperature > 0f) put("temperature", it.temperature.toDouble())
                            if (it.topK > 0) put("topK", it.topK)
                            if (it.topP > 0f) put("topP", it.topP.toDouble())
                        }
                        put("thinking", model.thinking)
                        put("speculative", model.speculative)
                        model.maxContext?.let { put("maxContext", it) }
                        put("vision", vision != null)
                    })
                })
            } catch (t: Throwable) {
                Logger.error("localllm: load failed: ${t.javaClass.simpleName}")
                invoke.reject(t.message ?: t.javaClass.simpleName)
            }
            }
        }
    }

    @Command
    fun generate(invoke: Invoke) {
        val args = invoke.parseArgs(GenerateArgs::class.java)
        val e = engine
        if (e == null) {
            invoke.reject("model_not_loaded")
            return
        }
        // A new answer starts only after the previous one has really stopped.
        val previous = job
        previous?.cancel()
        job = scope.launch {
            val channel = args.onEvent
            var chunks = 0
            var chars = 0
            val started = SystemClock.elapsedRealtime()
            var first = 0L
            var peakPss = 0L
            try {
                previous?.cancelAndJoin()
                val imageCount = args.images.size + args.history.sumOf { it.images.size }
                if (imageCount > 0 && visionName == null) throw IllegalStateException("no_vision")
                val past = args.history.map {
                    when {
                        it.role == "assistant" -> Message.model(it.content)
                        it.images.isNotEmpty() -> Message.user(withImages(it.content, it.images))
                        else -> Message.user(it.content)
                    }
                }
                val system = args.system?.let { Contents.of(it) }
                val p = args.params
                val model = loaded
                val schema = p?.jsonSchema?.takeIf { it.isNotBlank() }?.let { ResponseFormat.json(it) }
                val penalty = p?.takeIf {
                    it.repetitionPenalty != null || it.presencePenalty != null || it.frequencyPenalty != null
                }?.let { RepetitionPenaltyConfig(it.repetitionPenalty, it.presencePenalty, it.frequencyPenalty, it.penaltyWindow) }
                val ngram = p?.noRepeatNgram?.let { NoRepeatNgramConfig(it, p.ngramWindow) }
                val suppress = p?.suppressTokens?.takeIf { it.isNotEmpty() }?.let { SuppressTokensConfig(it.toList()) }
                val samplerConfig = sampler(p, model)
                val thinking = thinkingConfig(p, model)
                val speculative = speculativeConfig(p, model)
                val template = p?.chatTemplate?.takeIf { it.isNotBlank() }
                // Which Inspector values reach the model: names only, never the texts.
                val used = listOfNotNull(
                    "system".takeIf { system != null },
                    samplerConfig?.let { "sampler(k=${it.topK}, p=${it.topP}, t=${it.temperature}, seed=${it.seed})" },
                    "penalties".takeIf { penalty != null },
                    "ngram".takeIf { ngram != null },
                    "suppress(${suppress?.suppressTokens?.size})".takeIf { suppress != null },
                    p?.maxOutputTokens?.let { "max=$it" },
                    "thinking".takeIf { thinking != null },
                    "schema".takeIf { schema != null },
                    "template".takeIf { template != null },
                    "speculative".takeIf { speculative != null },
                    "images($imageCount)".takeIf { imageCount > 0 },
                )
                val toolBridge = ToolBridge(channel)
                bridge = toolBridge
                val tools = args.tools.map { tool(PageTool(it, toolBridge)) }
                Logger.info(
                    "localllm: generate with ${used.ifEmpty { listOf("model defaults") }.joinToString()}" +
                        if (tools.isEmpty()) "" else ", ${tools.size} tools"
                )
                val conversation = e.createConversation(
                    ConversationConfig(
                        systemInstruction = system,
                        initialMessages = past,
                        tools = tools,
                        samplerConfig = samplerConfig,
                        enableResponseFormat = schema != null,
                        chatTemplate = template,
                        speculativeDecodingConfig = speculative,
                    )
                )
                var stats: JSObject? = null
                conversation.use { c ->
                    active = c
                    val question = if (args.images.isEmpty()) Contents.of(args.prompt) else withImages(args.prompt, args.images)
                    c.sendMessageAsync(
                        question,
                        repetitionPenaltyConfig = penalty,
                        noRepeatNgramConfig = ngram,
                        suppressTokensConfig = suppress,
                        maxOutputToken = p?.maxOutputTokens,
                        thinkingConfig = thinking,
                        responseFormat = schema,
                    ).collect { message ->
                        // A model that reasons first sends its thoughts on a separate channel.
                        if (message.channels["thought"].isNullOrEmpty().not()) {
                            channel.send(JSObject().apply { put("thought", true) })
                        }
                        // A tool call is run through the page (ToolBridge), not shown as text.
                        val text = if (message.toolCalls.isEmpty()) message.toString() else ""
                        if (text.isNotEmpty()) {
                            if (first == 0L) first = SystemClock.elapsedRealtime() - started
                            chunks += 1
                            chars += text.length
                            if (chunks % 16 == 0) peakPss = maxOf(peakPss, pssMb())
                            channel.send(JSObject().apply { put("token", text) })
                        }
                    }
                    stats = benchmark(c)
                }
                val total = SystemClock.elapsedRealtime() - started
                Logger.info("localllm: generated $chunks chunks in $total ms")
                channel.send(JSObject().apply {
                    put("done", true)
                    put("chunks", chunks)
                    put("chars", chars)
                    put("firstMs", first)
                    put("totalMs", total)
                    put("peakPssMb", maxOf(peakPss, pssMb()))
                    put("memory", memory())
                    put("backend", backendName)
                    stats?.let { put("bench", it) }
                })
            } catch (t: CancellationException) {
                channel.send(JSObject().apply { put("cancelled", true) })
            } catch (t: Throwable) {
                Logger.error("localllm: generate failed: ${t.javaClass.simpleName}")
                channel.send(JSObject().apply { put("error", t.message ?: t.javaClass.simpleName) })
            } finally {
                active = null
                bridge?.close()
                bridge = null
            }
        }
        invoke.resolve()
    }

    /** The page ran a tool the model called; the model goes on with [ToolResultArgs.result]. */
    @Command
    fun toolResult(invoke: Invoke) {
        val args = invoke.parseArgs(ToolResultArgs::class.java)
        val waiting = bridge?.answer(args.id, args.result) ?: false
        invoke.resolve(JSObject().apply { put("accepted", waiting) })
    }

    /**
     * What was shared with "Podsumuj w lokalnym AI" since the last call (ADR 0054):
     * `{ text?, image? }` (image as a `data:` URI), or `{}` when nothing waits.
     */
    @Command
    fun takeShared(invoke: Invoke) {
        val item = SharedInbox.take()
        invoke.resolve(JSObject().apply {
            item?.text?.let { put("text", it) }
            item?.image?.let { put("image", it) }
        })
    }

    /** Opens the system print dialog for an artifact; "Zapisz jako PDF" there makes the file. */
    @Command
    fun printPdf(invoke: Invoke) {
        val args = invoke.parseArgs(PrintArgs::class.java)
        activity.runOnUiThread {
            try {
                ArtifactPrint.print(activity, args.title, args.html)
                invoke.resolve()
            } catch (t: Throwable) {
                Logger.error("localllm: print failed: ${t.javaClass.simpleName}")
                invoke.reject(t.message ?: t.javaClass.simpleName)
            }
        }
    }

    /** Runs a page with its scripts in [ArtifactPlayActivity]; resolves once it has closed. */
    @Command
    fun runArtifact(invoke: Invoke) {
        val args = invoke.parseArgs(RunArtifactArgs::class.java)
        if (!ArtifactPlayActivity.supported) {
            invoke.reject("artifact_old_android", "artifact_old_android")
            return
        }
        try {
            startActivityForResult(invoke, ArtifactPlayActivity.intent(activity, args.title, args.html), "artifactClosed")
        } catch (t: Throwable) {
            Logger.error("localllm: artifact player failed: ${t.javaClass.simpleName}")
            invoke.reject(t.message ?: t.javaClass.simpleName, "artifact_run_failed")
        }
    }

    @ActivityCallback
    fun artifactClosed(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode == ArtifactPlayActivity.RESULT_FAILED) invoke.reject("artifact_run_failed", "artifact_run_failed")
        else invoke.resolve()
    }

    @Command
    fun cancel(invoke: Invoke) {
        stopNative()
        job?.cancel()
        invoke.resolve()
    }

    /** Shows or updates the download notification; answers whether the user cancelled there. */
    @Command
    fun downloadNotice(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadNoticeArgs::class.java)
        try {
            val cancelled = DownloadService.update(
                activity.applicationContext,
                args.id,
                DownloadTexts(args.title, args.cancel, args.channel),
                args.percent,
            )
            invoke.resolve(JSObject().apply { put("cancelled", cancelled) })
        } catch (t: Throwable) {
            // E.g. Android refused a foreground service: the download still runs while the app is open.
            Logger.error("localllm: download notice failed: ${t.javaClass.simpleName}: ${t.message}")
            invoke.reject(t.message ?: t.javaClass.simpleName)
        }
    }

    /** The download ended: the notification goes away and the service stops. */
    @Command
    fun downloadStop(invoke: Invoke) {
        val args = invoke.parseArgs(DownloadStopArgs::class.java)
        DownloadService.stop(activity.applicationContext, args.id)
        invoke.resolve()
    }

    @Command
    fun unload(invoke: Invoke) {
        scope.launch {
            lifecycle.withLock { stopAndClose() }
            invoke.resolve()
        }
    }

    override fun onDestroy() {
        // Do not hang the main thread for long if the native side is slow to stop.
        runBlocking { withTimeoutOrNull(3000) { lifecycle.withLock { stopAndClose() } } }
        scope.cancel()
    }
}
