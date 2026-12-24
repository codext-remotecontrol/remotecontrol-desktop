package de.codext.remotecontrol.engine

import android.app.Activity
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.WindowManager
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import kotlin.concurrent.thread

private const val SESSION_EVENT = "onSessionEvent"

/** Stopped, not just paused: beside another app in split screen a paused app can still be seen. */
private val visibility = LifecycleEventObserver { _, event ->
  if (event == Lifecycle.Event.ON_START) Sessions.setInBackground(false)
  if (event == Lifecycle.Event.ON_STOP) Sessions.setInBackground(true)
}

private class EngineException(message: String) : CodedException("ERR_REMOTE_ENGINE", message, null)

class RemoteEngineModule : Module() {
  private var isPrivate = false
  private val context: Context
    get() = appContext.reactContext?.applicationContext ?: throw Exceptions.ReactContextLost()

  override fun definition() = ModuleDefinition {
    Name("RemoteEngine")
    Events(SESSION_EVENT)

    Function("initialize") { options: Map<String, Any?> ->
      val folder = File(context.noBackupFilesDir, "remotecontrol").apply { mkdirs() }
      thread(name = "rc-cleanup") { Snapshots(context).deleteAll() }
      Native.init(JSONObject(options).put("dataDir", folder.path).toString())
    }
    Function("fingerprint") { Native.fingerprint().orEmpty() }
    Function("hostFingerprint") { deviceId: String -> Native.hostFingerprint(deviceId) }
    Function("forgetHost") { deviceId: String -> Native.forgetHost(deviceId) }

    AsyncFunction("presence") { deviceIds: List<String>, relayUrl: String?, promise: Promise ->
      Native.presence(relayUrl, JSONArray(deviceIds).toString()) { json ->
        promise.answer(json) { it.getJSONObject("devices").toMap() }
      }
    }
    AsyncFunction("checkRelay") { url: String, promise: Promise ->
      Native.checkRelay(url) { json ->
        val r = JSONObject(json).toMap().filterValues { it != null }.toMutableMap()
        r.remove("latency_ms")?.let { r["latencyMs"] = it }
        promise.resolve(r)
      }
    }
    AsyncFunction("wake") { macs: List<String>, promise: Promise ->
      Native.wake(JSONArray(macs).toString()) { json -> promise.answer(json) { it.getInt("sent") } }
    }

    Function("connect") { options: Map<String, Any?> ->
      val o = JSONObject(options.filterValues { it != null })
      o.uriToPath("downloadsDir")
      Sessions.connect(context, o) { id, event ->
        sendEvent(SESSION_EVENT, mapOf("session" to id, "event" to event))
      }?.id ?: throw EngineException("These connection options are not valid")
    }
    Function("disconnect") { session: String -> Sessions.disconnect(session) }
    Function("command") { session: String, command: Map<String, Any?> ->
      val c = JSONObject(command)
      when (c.optString("t")) {
        "send-files" -> c.optJSONArray("paths")?.let { paths ->
          c.put("paths", JSONArray(List(paths.length()) { pathFromUri(paths.getString(it)) }))
        }
        "fetch-file" -> c.uriToPath("saveDir")
        "record" -> c.uriToPath("dir")
      }
      if (Sessions[session]?.command(c) == false) throw EngineException("Not a command: $c")
    }
    Function("retryWithPassword") { session: String, password: String -> Sessions[session]?.retry(password) }
    Function("acceptHostKey") { session: String -> Sessions[session]?.acceptHostKey() }
    Function("offeredFingerprint") { session: String -> Sessions[session]?.offeredFingerprint() }

    Function("text") { session: String, text: String -> forKeyBar(session)?.text(text) }
    Function("tapKey") { session: String, modifiers: Int, code: String -> forKeyBar(session)?.tapKey(modifiers, code) }
    Function("keyDown") { session: String, code: String -> forKeyBar(session)?.key(code, true) }
    Function("keyUp") { session: String, code: String -> Sessions[session]?.key(code, false) }

    AsyncFunction("sendClipboard") { session: String, options: Map<String, Any?>, promise: Promise ->
      val paste = options["paste"] == true
      val open = (if (paste) forKeyBar(session) else Sessions[session]) ?: return@AsyncFunction promise.resolve("empty")
      promise.answerFromThread("rc-clipboard") {
        open.sendClipboard(paste) ?: throw EngineException("The clipboard was not sent")
      }
    }
    AsyncFunction("saveToDownloads") { uri: String, mimeType: String?, promise: Promise ->
      promise.answerFromThread("rc-downloads") {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) throw EngineException("Needs Android 10")
        Downloads(context).take(File(pathFromUri(uri)), mimeType).toString()
      }
    }
    AsyncFunction("snapshot") { session: String, options: Map<String, Any?>, promise: Promise ->
      val maxWidth = (options["maxWidth"] as? Number)?.toInt() ?: Int.MAX_VALUE
      Handler(Looper.getMainLooper()).post {
        val screen = Sessions[session]?.screen
        if (screen == null) promise.resolve(null) else screen.snapshot(maxWidth, options["format"] == "png", promise::resolve)
      }
    }

    Function("setPrivate") { on: Boolean ->
      isPrivate = on
      onActivity(::applyPrivate)
    }

    OnActivityEntersForeground {
      onActivity {
        // The same observer counts only once.
        (it as? LifecycleOwner)?.lifecycle?.addObserver(visibility)
        applyPrivate(it)
      }
    }
    // The JavaScript that knew the handles is gone, for example after a reload.
    OnDestroy { Sessions.closeAll() }

    // The first view is the one requireNativeView finds without a name.
    View(RemoteScreenView::class) {
      Events(
        "onFirstFrame",
        "onModifiersUsed",
        "onKeyboardClosed",
        "onEditAction",
        "onZoomChange",
        "onToggleControls",
        "onInteraction",
      )
      Prop("session") { view: RemoteScreenView, id: String -> view.setSession(id) }
      Prop("pointerMode") { view: RemoteScreenView, mode: String -> view.setTrackpad(mode == "trackpad") }
      Prop("keyboard") { view: RemoteScreenView, shown: Boolean -> view.setKeyboard(shown) }
      Prop("inputEnabled") { view: RemoteScreenView, on: Boolean? -> view.setInputEnabled(on ?: true) }
      Prop("modifiers") { view: RemoteScreenView, bits: Int -> view.setModifiers(bits) }
      Prop("naturalScrolling") { view: RemoteScreenView, on: Boolean -> view.settings.naturalScrolling = on }
      Prop("pointerSpeed") { view: RemoteScreenView, speed: Float -> view.settings.pointerSpeed = speed }
      Prop("scrollSpeed") { view: RemoteScreenView, speed: Float -> view.settings.scrollSpeed = speed }
      Prop("haptics") { view: RemoteScreenView, on: Boolean -> view.settings.haptics = on }
      Prop("obscured") { view: RemoteScreenView, sides: Map<String, Float> ->
        view.setObscured(sides["left"] ?: 0f, sides["top"] ?: 0f, sides["right"] ?: 0f, sides["bottom"] ?: 0f)
      }
      AsyncFunction("resetZoom") { view: RemoteScreenView -> view.resetZoom() }
      OnViewDestroys { view: RemoteScreenView -> view.destroy() }
    }

    View(QrScannerView::class) {
      Name("QrScannerView")
      Events("onCode")
      OnViewDestroys { view: QrScannerView -> view.destroy() }
    }
  }

  private fun forKeyBar(id: String) = Sessions[id]?.also { it.screen?.onKeyBar() }

  /** On the main thread, which the events of the activity don't always come on. */
  private fun onActivity(block: (Activity) -> Unit) {
    Handler(Looper.getMainLooper()).post { appContext.currentActivity?.let(block) }
  }

  /** Keeps what the app shows out of the list of recent apps. */
  private fun applyPrivate(activity: Activity) {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
      activity.setRecentsScreenshotEnabled(!isPrivate)
    } else if (isPrivate) {
      // Older versions only know this, which also forbids screenshots.
      activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
    } else {
      activity.window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }
  }

  private fun Promise.answer(json: String, result: (JSONObject) -> Any?) {
    val answer = JSONObject(json)
    val error = answer.optString("error")
    if (error.isEmpty()) resolve(result(answer)) else reject(EngineException(error))
  }

  /** All other functions share one thread, which must not wait for something slow. */
  private fun Promise.answerFromThread(name: String, answer: () -> Any?) {
    thread(name = name) {
      try {
        resolve(answer())
      } catch (e: Exception) {
        reject(e as? CodedException ?: EngineException(e.message ?: e.toString()))
      }
    }
  }

  private fun JSONObject.uriToPath(key: String) {
    if (has(key)) put(key, pathFromUri(getString(key)))
  }

  private fun pathFromUri(s: String) = if (s.startsWith("file:")) Uri.parse(s).path ?: s else s
}
