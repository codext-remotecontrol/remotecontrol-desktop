package de.codext.remotecontrol.engine

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.os.SystemClock
import android.util.Log
import android.util.Size
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import androidx.lifecycle.LifecycleOwner
import expo.modules.kotlin.AppContext
import expo.modules.kotlin.viewevent.EventDispatcher
import expo.modules.kotlin.views.ExpoView
import java.util.concurrent.Executors

/** The back camera, reporting the QR codes it sees. Shows nothing without the camera permission. */
@SuppressLint("ViewConstructor")
class QrScannerView(context: Context, appContext: AppContext) : ExpoView(context, appContext) {
  private val onCode by EventDispatcher()

  /** The preview adds its own child later and needs a layout for that. */
  override val shouldUseAndroidLayout = true

  private val picture = PreviewView(context).apply {
    scaleType = PreviewView.ScaleType.FILL_CENTER
    // The default draws below the window, where rounded corners and transitions don't reach it.
    implementationMode = PreviewView.ImplementationMode.COMPATIBLE
  }
  private val executor = Executors.newSingleThreadExecutor { Thread(it, "rc-qr") }
  private val reader = QrReader()
  private var lastCode: String? = null
  private var reportedAt = 0L

  private var provider: ProcessCameraProvider? = null
  private var preview: Preview? = null
  private var analysis: ImageAnalysis? = null

  init {
    addView(picture, LayoutParams(MATCH_PARENT, MATCH_PARENT))
  }

  override fun onAttachedToWindow() {
    super.onAttachedToWindow()
    if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) return
    val ready = ProcessCameraProvider.getInstance(context)
    ready.addListener({
      try {
        if (isAttachedToWindow) start(ready.get())
      } catch (e: Exception) {
        Log.w("RemoteEngine", "camera: $e")
      }
    }, ContextCompat.getMainExecutor(context))
  }

  override fun onDetachedFromWindow() {
    stop()
    super.onDetachedFromWindow()
  }

  internal fun destroy() {
    stop()
    executor.shutdown()
  }

  private fun start(cameras: ProcessCameraProvider) {
    val owner = appContext.currentActivity as? LifecycleOwner ?: return
    stop()
    val shown = Preview.Builder().build().apply { surfaceProvider = picture.surfaceProvider }
    val read = ImageAnalysis.Builder()
      .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
      .setResolutionSelector(
        ResolutionSelector.Builder()
          .setResolutionStrategy(
            ResolutionStrategy(Size(1280, 720), ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER),
          )
          .build(),
      )
      .build()
      .apply { setAnalyzer(executor) { it.use(::look) } }
    provider = cameras
    preview = shown
    analysis = read
    cameras.bindToLifecycle(owner, CameraSelector.DEFAULT_BACK_CAMERA, shown, read)
  }

  private fun stop() {
    analysis?.clearAnalyzer()
    listOfNotNull(preview, analysis).forEach { provider?.unbind(it) }
    preview = null
    analysis = null
  }

  private fun look(image: ImageProxy) {
    val brightness = image.planes[0]
    val code = reader.read(brightness.buffer, brightness.rowStride, image.width, image.height) ?: return
    val now = SystemClock.uptimeMillis()
    if (code == lastCode && now - reportedAt < REPEAT_MS) return
    lastCode = code
    reportedAt = now
    onCode(mapOf("data" to code))
  }

  private companion object {
    const val REPEAT_MS = 1000L
  }
}
