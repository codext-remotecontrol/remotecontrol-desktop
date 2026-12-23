package de.codext.remotecontrol.engine

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Rect
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.PixelCopy
import android.view.PointerIcon
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.WindowInsets
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import com.facebook.react.uimanager.events.NativeGestureUtil
import expo.modules.kotlin.AppContext
import expo.modules.kotlin.viewevent.EventDispatcher
import expo.modules.kotlin.views.ExpoView
import java.io.File
import java.nio.ByteBuffer
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/** The computer's screen: its picture, the pointer above it, and every way to control it. */
@SuppressLint("ViewConstructor", "ClickableViewAccessibility")
class RemoteScreenView(context: Context, appContext: AppContext) : ExpoView(context, appContext) {
  private val onFirstFrame by EventDispatcher<Unit>()
  private val onModifiersUsed by EventDispatcher<Unit>()
  private val onKeyboardClosed by EventDispatcher<Unit>()
  private val onZoomChange by EventDispatcher()
  private val onToggleControls by EventDispatcher<Unit>()
  private val onInteraction by EventDispatcher()

  internal val settings = Settings()
  private val density = resources.displayMetrics.density
  private val surface = SurfaceView(context)
  private val pointerView = PointerView(context)
  private val pointer = Pointer(pointerView, settings)
  private val picture = Picture(surface, pointer, ::zoomChanged)
  private val input = InputSender(this) { onModifiersUsed(Unit) }
  private val keyboard = SoftKeyboard(this, input) { onKeyboardClosed(Unit) }
  private val mouse = MouseInput(picture, pointer, input, settings)
  private val touch = TouchInput(this, picture, pointer, input, settings, Actions())
  private val decoder = VideoDecoder(DecoderListener())
  private val screen = Screen()

  private var session: Session? = null
  private var surfaceReady = false
  private var firstFrameReported = false

  init {
    isFocusable = true
    isFocusableInTouchMode = true
    defaultFocusHighlightEnabled = false
    addView(surface)
    addView(pointerView)
    surface.holder.addCallback(SurfaceEvents())
  }

  fun setSession(id: String) {
    session?.hide(screen)
    val s = Sessions[id]
    session = s
    input.releaseAll()
    input.session = s
    touch.stop()
    pointer.setSession(s)
    picture.visible = false
    firstFrameReported = false
    connectSurface()
  }

  private fun connectSurface() {
    if (!surfaceReady) return
    session?.show(screen)
    decoder.setSurface(surface.holder.surface)
  }

  fun setTrackpad(on: Boolean) {
    settings.trackpad = on
    pointer.updateVisibility()
  }

  fun setKeyboard(shown: Boolean) = keyboard.setWanted(shown)

  fun setModifiers(bits: Int) {
    input.modifiers = bits
  }

  fun setObscured(left: Float, top: Float, right: Float, bottom: Float) =
    picture.setObscured(left * density, top * density, right * density, bottom * density)

  fun resetZoom() = picture.resetZoom()

  fun destroy() {
    touch.stop()
    input.releaseAll()
    keyboard.setWanted(false)
    session?.hide(screen)
    session = null
    input.session = null
    decoder.release()
  }

  override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) =
    setMeasuredDimension(MeasureSpec.getSize(widthMeasureSpec), MeasureSpec.getSize(heightMeasureSpec))

  override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
    picture.layout(r - l, b - t)
    pointerView.fitLayout()
  }

  override fun onAttachedToWindow() {
    super.onAttachedToWindow()
    post(::takeFreeFocus)
  }

  /** A real keyboard works without a tap first, but a text field that is being used keeps the focus. */
  private fun takeFreeFocus() {
    if (rootView.findFocus() == null) requestFocus()
  }

  override fun onFocusChanged(gainFocus: Boolean, direction: Int, previouslyFocusedRect: Rect?) {
    super.onFocusChanged(gainFocus, direction, previouslyFocusedRect)
    if (gainFocus) return
    input.releaseAll()
    keyboard.onFocusLost()
  }

  override fun onWindowFocusChanged(hasWindowFocus: Boolean) {
    super.onWindowFocusChanged(hasWindowFocus)
    if (hasWindowFocus) {
      takeFreeFocus()
      keyboard.onWindowFocus()
    } else {
      input.releaseAll()
    }
  }

  override fun onApplyWindowInsets(insets: WindowInsets): WindowInsets {
    post(keyboard::onInsets)
    return super.onApplyWindowInsets(insets)
  }

  override fun onCheckIsTextEditor() = keyboard.wanted

  override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection? = keyboard.connect(outAttrs)

  /** Before the on-screen keyboard, which would compose words from what a real one types. */
  override fun dispatchKeyEventPreIme(event: KeyEvent): Boolean {
    val code = domCode(event) ?: return super.dispatchKeyEventPreIme(event)
    input.key(code, event.action == KeyEvent.ACTION_DOWN)
    return true
  }

  override fun onTouchEvent(event: MotionEvent): Boolean {
    when (event.actionMasked) {
      MotionEvent.ACTION_DOWN -> {
        requestFocus()
        parent?.requestDisallowInterceptTouchEvent(true)
        NativeGestureUtil.notifyNativeGestureStarted(this, event)
        // Every report of the touch screen at once instead of all of them with the next display frame.
        requestUnbufferedDispatch(event)
        interaction(true)
      }
      MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
        NativeGestureUtil.notifyNativeGestureEnded(this, event)
        interaction(false)
      }
    }
    if (mouse.handles(event)) mouse.onTouch(event) else touch.onTouch(event)
    return true
  }

  override fun onHoverEvent(event: MotionEvent): Boolean {
    pointer.hiddenByFinger = false
    mouse.onHover(event)
    return true
  }

  override fun onGenericMotionEvent(event: MotionEvent) =
    (mouse.handles(event) && mouse.onGenericMotion(event)) || super.onGenericMotionEvent(event)

  override fun onResolvePointerIcon(event: MotionEvent, pointerIndex: Int): PointerIcon? =
    if (picture.visible) PointerIcon.getSystemIcon(context, PointerIcon.TYPE_NULL) else super.onResolvePointerIcon(event, pointerIndex)

  private var interacting = false
  private val reportIdle = Runnable {
    interacting = false
    onInteraction(mapOf("active" to false))
  }

  private fun interaction(active: Boolean) {
    removeCallbacks(reportIdle)
    if (!active) {
      postDelayed(reportIdle, IDLE_MS)
    } else if (!interacting) {
      interacting = true
      onInteraction(mapOf("active" to true))
    }
  }

  private var reportedZoom = 1f
  private var zoomReportedAt = 0L
  private val reportZoom = Runnable {
    val zoom = picture.viewport.zoom.coerceIn(1f, Viewport.MAX_ZOOM)
    if (zoom == reportedZoom) return@Runnable
    reportedZoom = zoom
    zoomReportedAt = SystemClock.uptimeMillis()
    onZoomChange(mapOf("scale" to zoom))
  }

  private fun zoomChanged(zoom: Float) {
    if (zoom == reportedZoom) return
    removeCallbacks(reportZoom)
    postDelayed(reportZoom, (zoomReportedAt + ZOOM_REPORT_MS - SystemClock.uptimeMillis()).coerceIn(0, ZOOM_REPORT_MS))
  }

  /** The picture without the pointer, as a file in the cache folder. */
  private fun snapshot(maxWidth: Int, png: Boolean, done: (String?) -> Unit) {
    if (!picture.visible) return done(null)
    val width = minOf(maxWidth, picture.viewport.pictureWidth.toInt()).coerceAtLeast(1)
    val height = (width * picture.viewport.pictureHeight / picture.viewport.pictureWidth).toInt().coerceAtLeast(1)
    val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
    PixelCopy.request(surface, bitmap, { result ->
      if (result != PixelCopy.SUCCESS) return@request done(null)
      thread(name = "rc-snapshot") { done(runCatching { save(bitmap, png) }.getOrNull()) }
    }, Handler(Looper.getMainLooper()))
  }

  private fun save(bitmap: Bitmap, png: Boolean): String {
    val now = System.currentTimeMillis()
    val folder = File(context.cacheDir, "remote-snapshots").apply { mkdirs() }
    folder.listFiles()?.forEach { if (now - it.lastModified() > SNAPSHOT_LIFE_MS) it.delete() }
    val file = File(folder, "$now.${if (png) "png" else "jpg"}")
    file.outputStream().use {
      bitmap.compress(if (png) Bitmap.CompressFormat.PNG else Bitmap.CompressFormat.JPEG, JPEG_QUALITY, it)
    }
    return Uri.fromFile(file).toString()
  }

  private inner class SurfaceEvents : SurfaceHolder.Callback {
    override fun surfaceCreated(holder: SurfaceHolder) {
      surfaceReady = true
      askForHighestRefreshRate(holder.surface)
      connectSurface()
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) = Unit

    override fun surfaceDestroyed(holder: SurfaceHolder) {
      surfaceReady = false
      picture.visible = false
      session?.hide(screen)
      decoder.clearSurface()
    }
  }

  private fun askForHighestRefreshRate(s: Surface) {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return
    val mode = display?.mode ?: return
    val fastest = display.supportedModes
      .filter { it.physicalWidth == mode.physicalWidth && it.physicalHeight == mode.physicalHeight }
      .maxOf { it.refreshRate }
    s.setFrameRate(fastest, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT)
  }

  private inner class DecoderListener : VideoDecoder.Listener {
    override fun requestKeyframe() {
      session?.requestKeyframe()
    }

    override fun onPicture(width: Int, height: Int) {
      post {
        if (!surfaceReady) return@post
        picture.setSize(width, height)
        picture.visible = true
        if (!firstFrameReported) {
          firstFrameReported = true
          onFirstFrame(Unit)
        }
      }
    }
  }

  private inner class Screen : SessionScreen {
    private val cursorPending = AtomicBoolean()
    private val updateCursor = Runnable {
      cursorPending.set(false)
      pointer.onHost()
    }

    override fun onVideo(data: ByteBuffer, key: Boolean) = decoder.onVideo(data, key)

    override fun onCursor() {
      if (cursorPending.compareAndSet(false, true)) postOnAnimation(updateCursor)
    }

    override fun snapshot(maxWidth: Int, png: Boolean, done: (String?) -> Unit) =
      this@RemoteScreenView.snapshot(maxWidth, png, done)

    override fun onStatus(connected: Boolean) {
      if (connected) return
      decoder.reset()
      post {
        input.releaseAll()
        touch.stop()
      }
    }
  }

  private inner class Actions : TouchActions {
    override fun toggleControls() = onToggleControls(Unit)

    override fun hapticClick() = haptic(HapticFeedbackConstants.CONTEXT_CLICK)

    override fun hapticStrong() = haptic(HapticFeedbackConstants.LONG_PRESS)

    private fun haptic(kind: Int) {
      if (settings.haptics) performHapticFeedback(kind)
    }
  }

  private companion object {
    const val IDLE_MS = 300L
    const val ZOOM_REPORT_MS = 100L
    const val JPEG_QUALITY = 85
    const val SNAPSHOT_LIFE_MS = 24 * 60 * 60 * 1000L
  }
}
