package app.airhand.android.ui

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureFailure
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.TotalCaptureResult
import android.hardware.camera2.params.MeteringRectangle
import android.media.ExifInterface
import android.media.ImageReader
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import android.util.Size
import android.view.HapticFeedbackConstants
import android.view.OrientationEventListener
import android.view.Surface
import android.view.TextureView
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.Send
import androidx.compose.material.icons.outlined.Cameraswitch
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.FlashOff
import androidx.compose.material.icons.outlined.FlashOn
import androidx.compose.material.icons.outlined.PhotoCamera
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.lifecycleScope
import app.airhand.android.R
import app.airhand.android.core.ClipFiles
import app.airhand.android.ui.theme.AirhandTheme
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * 内置真·连拍相机（Camera2 + Jetpack Compose，无需外部系统相机来回跳转）：
 * * 点按快门即拍即存、留在取景框内可连续多拍；
 * * 长按快门自动进入高速连拍模式，松手即停；
 * * 底部实时展示缩略图胶片条，支持单张删除、点击对焦、闪光灯/补光、前后摄切换与一键批量回传发送。
 */
class BurstCameraActivity : ComponentActivity() {
    private data class CapturedShot(
        val id: Long,
        val file: File,
        val thumb: ImageBitmap?,
    )

    private var hasCameraPermission by mutableStateOf(false)
    private var torchSupported by mutableStateOf(false)
    private var torchOn by mutableStateOf(false)
    private var canSwitchCamera by mutableStateOf(false)
    private var lensFacing by mutableIntStateOf(CameraCharacteristics.LENS_FACING_BACK)
    private var cameraReady by mutableStateOf(false)
    private var shutterFlashTick by mutableIntStateOf(0)
    private var finishingSend by mutableStateOf(false)
    private var showDiscardConfirm by mutableStateOf(false)
    private val capturedShots = mutableStateListOf<CapturedShot>()

    private var cameraThread: HandlerThread? = null
    private var cameraHandler: Handler? = null
    private var cameraDevice: CameraDevice? = null
    private var captureSession: CameraCaptureSession? = null
    private var previewRequestBuilder: CaptureRequest.Builder? = null
    private var previewSurface: Surface? = null
    private var imageReader: ImageReader? = null
    private var textureViewRef: TextureView? = null
    private var previewSize = Size(1280, 720)
    private var jpegSize = Size(1920, 1080)
    private var sensorOrientation = 90
    private var activeArraySize: Rect? = null
    private var maxAfRegions = 0
    private var maxAeRegions = 0
    private var resetAfRunnable: Runnable? = null

    private val cameraGen = AtomicInteger(0)
    private val inFlightHardware = AtomicInteger(0)
    private val inFlightDiskWrites = AtomicInteger(0)
    private val shotIdGen = AtomicLong(0L)
    private val delivered = AtomicBoolean(false)
    private val limitToastShown = AtomicBoolean(false)
    @Volatile
    private var pendingDeliver = false
    @Volatile
    private var lastDeviceOrientationDeg = -1

    private var orientationListener: OrientationEventListener? = null

    private val requestCamera = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        hasCameraPermission = granted
        if (granted) {
            textureViewRef?.takeIf { it.isAvailable }?.let { openCamera(it) }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        hasCameraPermission = ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) ==
            PackageManager.PERMISSION_GRANTED
        detectCameraCapabilities()
        orientationListener = object : OrientationEventListener(this) {
            override fun onOrientationChanged(orientation: Int) {
                if (orientation == ORIENTATION_UNKNOWN) return
                lastDeviceOrientationDeg = ((orientation + 45) / 90 * 90) % 360
            }
        }
        if (!hasCameraPermission) {
            requestCamera.launch(Manifest.permission.CAMERA)
        }
        setContent {
            AirhandTheme(dark = true) {
                BurstCameraScreen(
                    hasPermission = hasCameraPermission,
                    cameraReady = cameraReady,
                    torchSupported = torchSupported,
                    torchOn = torchOn,
                    canSwitchCamera = canSwitchCamera,
                    shots = capturedShots,
                    shutterFlashTick = shutterFlashTick,
                    finishingSend = finishingSend,
                    showDiscardConfirm = showDiscardConfirm,
                    onRequestClose = { handleRequestClose() },
                    onDismissDiscard = { showDiscardConfirm = false },
                    onConfirmDiscard = {
                        showDiscardConfirm = false
                        discardAllAndFinish()
                    },
                    onRequestPermission = { requestCamera.launch(Manifest.permission.CAMERA) },
                    onToggleTorch = { toggleTorch() },
                    onSwitchCamera = { switchCamera() },
                    onCaptureShot = { triggerCapture() },
                    canCaptureMore = { canAcceptNextShot() },
                    onTapFocus = { x, y, w, h -> focusAt(x, y, w, h) },
                    onDeleteShot = { shot -> deleteShot(shot) },
                    onClearAll = { clearAllShots() },
                    onSend = { requestDeliverShots() },
                    onBindTextureView = { tv ->
                        textureViewRef = tv
                        tv.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                            override fun onSurfaceTextureAvailable(surface: SurfaceTexture, width: Int, height: Int) {
                                configureTransform(tv, width, height)
                                if (hasCameraPermission) openCamera(tv)
                            }

                            override fun onSurfaceTextureSizeChanged(surface: SurfaceTexture, width: Int, height: Int) {
                                configureTransform(tv, width, height)
                            }

                            override fun onSurfaceTextureDestroyed(surface: SurfaceTexture): Boolean {
                                closeCamera()
                                return true
                            }

                            override fun onSurfaceTextureUpdated(surface: SurfaceTexture) = Unit
                        }
                        if (tv.isAvailable && hasCameraPermission) {
                            configureTransform(tv, tv.width, tv.height)
                            openCamera(tv)
                        }
                    },
                    onRelease = { closeCamera() },
                )
            }
        }
    }

    override fun onResume() {
        super.onResume()
        hasCameraPermission = ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) ==
            PackageManager.PERMISSION_GRANTED
        orientationListener?.takeIf { it.canDetectOrientation() }?.enable()
        startCameraThread()
        textureViewRef?.takeIf { it.isAvailable && hasCameraPermission && cameraDevice == null }?.let { openCamera(it) }
    }

    override fun onPause() {
        orientationListener?.disable()
        closeCamera()
        stopCameraThread()
        super.onPause()
    }

    override fun onDestroy() {
        if (!delivered.get()) {
            val leftovers = capturedShots.map { it.file }
            leftovers.forEach { runCatching { it.delete() } }
        }
        super.onDestroy()
    }

    private fun detectCameraCapabilities() {
        val mgr = getSystemService(Context.CAMERA_SERVICE) as CameraManager
        val ids = runCatching { mgr.cameraIdList }.getOrNull().orEmpty()
        var hasBack = false
        var hasFront = false
        for (id in ids) {
            val facing = runCatching {
                mgr.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING)
            }.getOrNull()
            if (facing == CameraCharacteristics.LENS_FACING_BACK) hasBack = true
            if (facing == CameraCharacteristics.LENS_FACING_FRONT) hasFront = true
        }
        canSwitchCamera = hasBack && hasFront
        if (!hasBack && hasFront) {
            lensFacing = CameraCharacteristics.LENS_FACING_FRONT
        }
    }

    private fun startCameraThread() {
        if (cameraThread != null) return
        val thread = HandlerThread("airhand-burst-camera").apply { start() }
        cameraThread = thread
        cameraHandler = Handler(thread.looper)
    }

    private fun stopCameraThread() {
        cameraThread?.quitSafely()
        runCatching { cameraThread?.join(500) }
        cameraThread = null
        cameraHandler = null
    }

    @SuppressLint("MissingPermission")
    private fun openCamera(tv: TextureView) {
        if (!hasCameraPermission || cameraDevice != null || delivered.get()) return
        startCameraThread()
        val mgr = getSystemService(Context.CAMERA_SERVICE) as CameraManager
        val camId = pickCameraId(mgr, lensFacing) ?: return
        val gen = cameraGen.incrementAndGet()
        runCatching {
            val chars = mgr.getCameraCharacteristics(camId)
            torchSupported = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true
            if (!torchSupported) torchOn = false
            sensorOrientation = chars.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90
            activeArraySize = chars.get(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE)
            maxAfRegions = chars.get(CameraCharacteristics.CONTROL_MAX_REGIONS_AF) ?: 0
            maxAeRegions = chars.get(CameraCharacteristics.CONTROL_MAX_REGIONS_AE) ?: 0
            val map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
            val jpegSizes = map?.getOutputSizes(ImageFormat.JPEG)?.toList().orEmpty()
            val prevSizes = map?.getOutputSizes(SurfaceTexture::class.java)?.toList().orEmpty()
            jpegSize = chooseJpegSize(jpegSizes)
            previewSize = choosePreviewSize(prevSizes, jpegSize)
            runOnUiThread { configureTransform(tv, tv.width, tv.height) }
            mgr.openCamera(
                camId,
                object : CameraDevice.StateCallback() {
                    override fun onOpened(camera: CameraDevice) {
                        if (gen != cameraGen.get()) {
                            camera.close()
                            return
                        }
                        cameraDevice = camera
                        createSession(camera, tv, gen)
                    }

                    override fun onDisconnected(camera: CameraDevice) {
                        camera.close()
                        if (cameraDevice === camera) {
                            cameraDevice = null
                            runOnUiThread { cameraReady = false }
                        }
                    }

                    override fun onError(camera: CameraDevice, error: Int) {
                        Log.w(TAG, "Burst Camera2 open error: $error")
                        camera.close()
                        if (cameraDevice === camera) {
                            cameraDevice = null
                            runOnUiThread { cameraReady = false }
                        }
                    }
                },
                cameraHandler,
            )
        }.onFailure {
            Log.w(TAG, "Failed to open camera for burst capture", it)
        }
    }

    private fun createSession(camera: CameraDevice, tv: TextureView, gen: Int) {
        val st = tv.surfaceTexture ?: return
        st.setDefaultBufferSize(previewSize.width, previewSize.height)
        val pSurface = Surface(st)
        previewSurface?.release()
        previewSurface = pSurface

        val reader = ImageReader.newInstance(jpegSize.width, jpegSize.height, ImageFormat.JPEG, 4)
        imageReader?.close()
        imageReader = reader
        reader.setOnImageAvailableListener({ r ->
            val img = runCatching { r.acquireNextImage() }.getOrNull() ?: return@setOnImageAvailableListener
            val bytes = try {
                val buf = img.planes[0].buffer
                ByteArray(buf.remaining()).also { buf.get(it) }
            } catch (e: Exception) {
                Log.w(TAG, "Failed to read captured JPEG", e)
                null
            } finally {
                img.close()
            }
            if (bytes == null || bytes.isEmpty()) return@setOnImageAvailableListener
            inFlightDiskWrites.incrementAndGet()
            lifecycleScope.launch(Dispatchers.IO) {
                try {
                    val file = ClipFiles.newCameraDropFile(applicationContext)
                    file.writeBytes(bytes)
                    val thumb = decodeThumbnail(file)
                    val shot = CapturedShot(shotIdGen.incrementAndGet(), file, thumb)
                    withContext(Dispatchers.Main) {
                        if (!delivered.get()) {
                            capturedShots.add(shot)
                        } else {
                            runCatching { file.delete() }
                        }
                    }
                } catch (e: Exception) {
                    Log.w(TAG, "Failed to save burst photo", e)
                } finally {
                    inFlightDiskWrites.decrementAndGet()
                    withContext(Dispatchers.Main) {
                        maybeFinishAfterSaves()
                    }
                }
            }
        }, cameraHandler)

        runCatching {
            val req = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                addTarget(pSurface)
                set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO)
                set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON)
                set(CaptureRequest.CONTROL_AWB_MODE, CaptureRequest.CONTROL_AWB_MODE_AUTO)
                if (torchOn && torchSupported) {
                    set(CaptureRequest.FLASH_MODE, CaptureRequest.FLASH_MODE_TORCH)
                }
            }
            previewRequestBuilder = req
            @Suppress("DEPRECATION")
            camera.createCaptureSession(
                listOf(pSurface, reader.surface),
                object : CameraCaptureSession.StateCallback() {
                    override fun onConfigured(session: CameraCaptureSession) {
                        if (gen != cameraGen.get() || cameraDevice == null) {
                            runCatching { session.close() }
                            return
                        }
                        captureSession = session
                        runCatching { session.setRepeatingRequest(req.build(), null, cameraHandler) }
                        runOnUiThread { cameraReady = true }
                    }

                    override fun onConfigureFailed(session: CameraCaptureSession) {
                        Log.w(TAG, "Burst Camera2 session configure failed")
                        runOnUiThread { cameraReady = false }
                    }
                },
                cameraHandler,
            )
        }.onFailure {
            Log.w(TAG, "Burst createCaptureSession failed", it)
        }
    }

    private fun closeCamera() {
        cameraGen.incrementAndGet()
        resetAfRunnable?.let { cameraHandler?.removeCallbacks(it) }
        resetAfRunnable = null
        inFlightHardware.set(0)
        runCatching { captureSession?.close() }
        captureSession = null
        previewRequestBuilder = null
        runCatching { cameraDevice?.close() }
        cameraDevice = null
        runCatching { imageReader?.close() }
        imageReader = null
        runCatching { previewSurface?.release() }
        previewSurface = null
        cameraReady = false
    }

    private fun toggleTorch() {
        if (!torchSupported) return
        torchOn = !torchOn
        val session = captureSession ?: return
        val req = previewRequestBuilder ?: return
        runCatching {
            req.set(
                CaptureRequest.FLASH_MODE,
                if (torchOn) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF,
            )
            session.setRepeatingRequest(req.build(), null, cameraHandler)
        }
    }

    private fun switchCamera() {
        if (!canSwitchCamera || finishingSend) return
        lensFacing = if (lensFacing == CameraCharacteristics.LENS_FACING_BACK) {
            CameraCharacteristics.LENS_FACING_FRONT
        } else {
            CameraCharacteristics.LENS_FACING_BACK
        }
        torchOn = false
        closeCamera()
        textureViewRef?.takeIf { it.isAvailable && hasCameraPermission }?.let { openCamera(it) }
    }

    private fun canAcceptNextShot(): Boolean {
        if (finishingSend || delivered.get()) return false
        val total = capturedShots.size + inFlightHardware.get() + inFlightDiskWrites.get()
        if (total >= MAX_BURST_SHOTS) {
            if (limitToastShown.compareAndSet(false, true)) {
                Toast.makeText(
                    applicationContext,
                    getString(R.string.burst_camera_limit_reached, MAX_BURST_SHOTS),
                    Toast.LENGTH_SHORT,
                ).show()
            }
            return false
        }
        limitToastShown.set(false)
        return inFlightHardware.get() < MAX_INFLIGHT_CAPTURES
    }

    private fun triggerCapture(): Boolean {
        if (!canAcceptNextShot()) return false
        val camera = cameraDevice ?: return false
        val session = captureSession ?: return false
        val reader = imageReader ?: return false
        val handler = cameraHandler ?: return false

        inFlightHardware.incrementAndGet()
        shutterFlashTick++
        val doneFlag = AtomicBoolean(false)
        fun releaseHardwareSlot() {
            if (doneFlag.compareAndSet(false, true)) {
                inFlightHardware.decrementAndGet()
                runOnUiThread { maybeFinishAfterSaves() }
            }
        }

        val jpegOri = computeJpegOrientation()
        handler.post {
            runCatching {
                val req = camera.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE).apply {
                    addTarget(reader.surface)
                    set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO)
                    set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                    set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON)
                    set(CaptureRequest.CONTROL_AWB_MODE, CaptureRequest.CONTROL_AWB_MODE_AUTO)
                    set(CaptureRequest.JPEG_QUALITY, 92.toByte())
                    set(CaptureRequest.JPEG_ORIENTATION, jpegOri)
                    if (torchOn && torchSupported) {
                        set(CaptureRequest.FLASH_MODE, CaptureRequest.FLASH_MODE_TORCH)
                    }
                }
                session.capture(
                    req.build(),
                    object : CameraCaptureSession.CaptureCallback() {
                        override fun onCaptureCompleted(
                            session: CameraCaptureSession,
                            request: CaptureRequest,
                            result: TotalCaptureResult,
                        ) {
                            releaseHardwareSlot()
                        }

                        override fun onCaptureFailed(
                            session: CameraCaptureSession,
                            request: CaptureRequest,
                            failure: CaptureFailure,
                        ) {
                            Log.w(TAG, "Burst capture failed: reason=${failure.reason}")
                            releaseHardwareSlot()
                        }

                        override fun onCaptureSequenceAborted(session: CameraCaptureSession, sequenceId: Int) {
                            releaseHardwareSlot()
                        }
                    },
                    handler,
                )
            }.onFailure {
                Log.w(TAG, "Burst capture submit failed", it)
                releaseHardwareSlot()
            }
        }
        return true
    }

    private fun focusAt(x: Float, y: Float, viewW: Float, viewH: Float) {
        if (viewW <= 0f || viewH <= 0f) return
        val active = activeArraySize ?: return
        val session = captureSession ?: return
        val req = previewRequestBuilder ?: return
        val handler = cameraHandler ?: return
        if (maxAfRegions <= 0 && maxAeRegions <= 0) return

        val nx = (x / viewW).coerceIn(0f, 1f)
        val ny = (y / viewH).coerceIn(0f, 1f)
        val dispRot = currentDisplayRotationDeg()
        val relative = (sensorOrientation - dispRot + 360) % 360
        val mirroredX = if (lensFacing == CameraCharacteristics.LENS_FACING_FRONT) 1f - nx else nx
        val (sx, sy) = when (relative) {
            90 -> ny to (1f - mirroredX)
            180 -> (1f - mirroredX) to (1f - ny)
            270 -> (1f - ny) to mirroredX
            else -> mirroredX to ny
        }
        val cx = active.left + (sx * active.width()).roundToInt()
        val cy = active.top + (sy * active.height()).roundToInt()
        val halfW = (active.width() * 0.08f).roundToInt().coerceAtLeast(1)
        val halfH = (active.height() * 0.08f).roundToInt().coerceAtLeast(1)
        val rect = Rect(
            (cx - halfW).coerceIn(active.left, active.right - 1),
            (cy - halfH).coerceIn(active.top, active.bottom - 1),
            (cx + halfW).coerceIn(active.left + 1, active.right),
            (cy + halfH).coerceIn(active.top + 1, active.bottom),
        )
        val regions = arrayOf(MeteringRectangle(rect, MeteringRectangle.METERING_WEIGHT_MAX))

        handler.post {
            runCatching {
                resetAfRunnable?.let { handler.removeCallbacks(it) }
                if (maxAfRegions > 0) req.set(CaptureRequest.CONTROL_AF_REGIONS, regions)
                if (maxAeRegions > 0) req.set(CaptureRequest.CONTROL_AE_REGIONS, regions)
                req.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_AUTO)
                req.set(CaptureRequest.CONTROL_AF_TRIGGER, CaptureRequest.CONTROL_AF_TRIGGER_START)
                session.capture(req.build(), null, handler)
                req.set(CaptureRequest.CONTROL_AF_TRIGGER, CaptureRequest.CONTROL_AF_TRIGGER_IDLE)
                session.setRepeatingRequest(req.build(), null, handler)

                val restore = Runnable {
                    runCatching {
                        val s = captureSession ?: return@Runnable
                        val b = previewRequestBuilder ?: return@Runnable
                        b.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                        b.set(CaptureRequest.CONTROL_AF_TRIGGER, CaptureRequest.CONTROL_AF_TRIGGER_IDLE)
                        s.setRepeatingRequest(b.build(), null, handler)
                    }
                }
                resetAfRunnable = restore
                handler.postDelayed(restore, 2500L)
            }
        }
    }

    private fun deleteShot(shot: CapturedShot) {
        if (finishingSend) return
        capturedShots.remove(shot)
        limitToastShown.set(false)
        lifecycleScope.launch(Dispatchers.IO) {
            runCatching { shot.file.delete() }
        }
    }

    private fun clearAllShots() {
        if (finishingSend || capturedShots.isEmpty()) return
        val files = capturedShots.map { it.file }
        capturedShots.clear()
        limitToastShown.set(false)
        lifecycleScope.launch(Dispatchers.IO) {
            files.forEach { runCatching { it.delete() } }
        }
    }

    private fun handleRequestClose() {
        if (finishingSend) return
        if (capturedShots.isEmpty() && inFlightHardware.get() == 0 && inFlightDiskWrites.get() == 0) {
            finish()
        } else {
            showDiscardConfirm = true
        }
    }

    private fun discardAllAndFinish() {
        val files = capturedShots.map { it.file }
        capturedShots.clear()
        files.forEach { runCatching { it.delete() } }
        closeCamera()
        setResult(Activity.RESULT_CANCELED)
        finish()
    }

    private fun requestDeliverShots() {
        if (finishingSend || delivered.get()) return
        if (capturedShots.isEmpty() && inFlightHardware.get() == 0 && inFlightDiskWrites.get() == 0) return
        finishingSend = true
        pendingDeliver = true
        if (inFlightHardware.get() == 0 && inFlightDiskWrites.get() == 0) {
            deliverShotsNow()
        } else {
            // 兜底等待至多 1.5s，确保刚按下的最后一张落盘后再返回
            lifecycleScope.launch {
                delay(1500L)
                if (pendingDeliver && !delivered.get()) {
                    deliverShotsNow()
                }
            }
        }
    }

    private fun maybeFinishAfterSaves() {
        if (pendingDeliver && inFlightHardware.get() == 0 && inFlightDiskWrites.get() == 0) {
            deliverShotsNow()
        }
    }

    private fun deliverShotsNow() {
        if (!delivered.compareAndSet(false, true)) return
        pendingDeliver = false
        val paths = ArrayList(capturedShots.map { it.file.absolutePath })
        closeCamera()
        if (paths.isEmpty()) {
            setResult(Activity.RESULT_CANCELED)
        } else {
            setResult(Activity.RESULT_OK, Intent().putStringArrayListExtra(EXTRA_BURST_PATHS, paths))
        }
        finish()
    }

    private fun currentDisplayRotation(): Int = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        display?.rotation ?: Surface.ROTATION_0
    } else {
        @Suppress("DEPRECATION")
        windowManager.defaultDisplay?.rotation ?: Surface.ROTATION_0
    }

    private fun currentDisplayRotationDeg(): Int = when (currentDisplayRotation()) {
        Surface.ROTATION_90 -> 90
        Surface.ROTATION_180 -> 180
        Surface.ROTATION_270 -> 270
        else -> 0
    }

    private fun computeJpegOrientation(): Int {
        val deviceDeg = if (lastDeviceOrientationDeg >= 0) {
            lastDeviceOrientationDeg
        } else {
            when (currentDisplayRotation()) {
                Surface.ROTATION_90 -> 270
                Surface.ROTATION_180 -> 180
                Surface.ROTATION_270 -> 90
                else -> 0
            }
        }
        val signedDeg = if (lensFacing == CameraCharacteristics.LENS_FACING_FRONT) -deviceDeg else deviceDeg
        return (sensorOrientation + signedDeg + 360) % 360
    }

    private fun pickCameraId(mgr: CameraManager, preferredFacing: Int): String? {
        val ids = runCatching { mgr.cameraIdList }.getOrNull().orEmpty()
        return ids.firstOrNull { id ->
            runCatching {
                mgr.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING) == preferredFacing
            }.getOrDefault(false)
        } ?: ids.firstOrNull()
    }

    private fun chooseJpegSize(sizes: List<Size>): Size {
        if (sizes.isEmpty()) return Size(1920, 1080)
        // 兼顾清晰度与高速连拍落盘速度：优先长边 <= 4096 且总像素 <= 1250 万的最大分辨率
        val preferred = sizes.filter {
            maxOf(it.width, it.height) <= 4096 && it.width.toLong() * it.height.toLong() <= 12_500_000L
        }
        return preferred.maxByOrNull { it.width.toLong() * it.height.toLong() }
            ?: sizes.minByOrNull { it.width.toLong() * it.height.toLong() }
            ?: Size(1920, 1080)
    }

    private fun choosePreviewSize(sizes: List<Size>, targetJpeg: Size): Size {
        if (sizes.isEmpty()) return Size(1280, 720)
        val targetRatio = targetJpeg.width.toFloat() / targetJpeg.height.coerceAtLeast(1).toFloat()
        val capped = sizes.filter { maxOf(it.width, it.height) <= 1920 }
        val pool = capped.ifEmpty { sizes }
        val sameRatio = pool.filter {
            val r = it.width.toFloat() / it.height.coerceAtLeast(1).toFloat()
            abs(r - targetRatio) <= 0.08f
        }
        return sameRatio.maxByOrNull { it.width.toLong() * it.height.toLong() }
            ?: pool.minByOrNull {
                val r = it.width.toFloat() / it.height.coerceAtLeast(1).toFloat()
                abs(r - targetRatio)
            }
            ?: Size(1280, 720)
    }

    private fun configureTransform(tv: TextureView, viewW: Int, viewH: Int) {
        if (viewW <= 0 || viewH <= 0) return
        val displayRot = currentDisplayRotation()
        val viewRotDeg = when (displayRot) {
            Surface.ROTATION_90 -> 90
            Surface.ROTATION_180 -> 180
            Surface.ROTATION_270 -> 270
            else -> 0
        }
        val rotated = (sensorOrientation - viewRotDeg + 360) % 180 == 90
        val bufW = (if (rotated) previewSize.height else previewSize.width).toFloat()
        val bufH = (if (rotated) previewSize.width else previewSize.height).toFloat()

        val matrix = Matrix()
        val viewRect = RectF(0f, 0f, viewW.toFloat(), viewH.toFloat())
        val cx = viewRect.centerX()
        val cy = viewRect.centerY()
        if (displayRot == Surface.ROTATION_90 || displayRot == Surface.ROTATION_270) {
            val bufferRect = RectF(0f, 0f, previewSize.height.toFloat(), previewSize.width.toFloat())
            bufferRect.offset(cx - bufferRect.centerX(), cy - bufferRect.centerY())
            matrix.setRectToRect(viewRect, bufferRect, Matrix.ScaleToFit.FILL)
            val scale = maxOf(
                viewH.toFloat() / previewSize.height.toFloat(),
                viewW.toFloat() / previewSize.width.toFloat(),
            )
            matrix.postScale(scale, scale, cx, cy)
            matrix.postRotate((90 * (displayRot - 2)).toFloat(), cx, cy)
        } else {
            val scale = maxOf(viewW / bufW, viewH / bufH)
            val sx = (bufW * scale) / viewW
            val sy = (bufH * scale) / viewH
            matrix.postScale(sx, sy, cx, cy)
            if (displayRot == Surface.ROTATION_180) {
                matrix.postRotate(180f, cx, cy)
            }
        }
        tv.setTransform(matrix)
    }

    private fun decodeThumbnail(file: File): ImageBitmap? = runCatching {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.absolutePath, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= 180) {
            sample *= 2
        }
        val opts = BitmapFactory.Options().apply { inSampleSize = sample }
        val raw = BitmapFactory.decodeFile(file.absolutePath, opts) ?: return null
        val ori = runCatching {
            ExifInterface(file.absolutePath).getAttributeInt(
                ExifInterface.TAG_ORIENTATION,
                ExifInterface.ORIENTATION_NORMAL,
            )
        }.getOrDefault(ExifInterface.ORIENTATION_NORMAL)
        val m = Matrix()
        when (ori) {
            ExifInterface.ORIENTATION_ROTATE_90 -> m.setRotate(90f)
            ExifInterface.ORIENTATION_ROTATE_180 -> m.setRotate(180f)
            ExifInterface.ORIENTATION_ROTATE_270 -> m.setRotate(270f)
            ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> m.setScale(-1f, 1f)
            ExifInterface.ORIENTATION_FLIP_VERTICAL -> m.setScale(1f, -1f)
            ExifInterface.ORIENTATION_TRANSPOSE -> {
                m.setRotate(90f)
                m.postScale(-1f, 1f)
            }
            ExifInterface.ORIENTATION_TRANSVERSE -> {
                m.setRotate(270f)
                m.postScale(-1f, 1f)
            }
            else -> return raw.asImageBitmap()
        }
        val rotated = Bitmap.createBitmap(raw, 0, 0, raw.width, raw.height, m, true)
        if (rotated !== raw) raw.recycle()
        rotated.asImageBitmap()
    }.getOrNull()

    companion object {
        private const val TAG = "BurstCamera"
        const val EXTRA_BURST_PATHS = "burst_paths"
        private const val MAX_BURST_SHOTS = 50
        private const val MAX_INFLIGHT_CAPTURES = 2
        private const val HOLD_BURST_DELAY_MS = 280L
        private const val HOLD_BURST_INTERVAL_MS = 130L
    }

    @Composable
    private fun BurstCameraScreen(
        hasPermission: Boolean,
        cameraReady: Boolean,
        torchSupported: Boolean,
        torchOn: Boolean,
        canSwitchCamera: Boolean,
        shots: List<CapturedShot>,
        shutterFlashTick: Int,
        finishingSend: Boolean,
        showDiscardConfirm: Boolean,
        onRequestClose: () -> Unit,
        onDismissDiscard: () -> Unit,
        onConfirmDiscard: () -> Unit,
        onRequestPermission: () -> Unit,
        onToggleTorch: () -> Unit,
        onSwitchCamera: () -> Unit,
        onCaptureShot: () -> Boolean,
        canCaptureMore: () -> Boolean,
        onTapFocus: (Float, Float, Float, Float) -> Unit,
        onDeleteShot: (CapturedShot) -> Unit,
        onClearAll: () -> Unit,
        onSend: () -> Unit,
        onBindTextureView: (TextureView) -> Unit,
        onRelease: () -> Unit,
    ) {
        val scope = rememberCoroutineScope()
        val hostView = LocalView.current
        val density = LocalDensity.current
        var shutterPressed by remember { mutableStateOf(false) }
        var burstHolding by remember { mutableStateOf(false) }
        var focusPoint by remember { mutableStateOf<Offset?>(null) }
        var focusTick by remember { mutableIntStateOf(0) }
        val flashAlpha = remember { Animatable(0f) }
        val stripState = rememberLazyListState()

        BackHandler(enabled = !finishingSend) { onRequestClose() }

        LaunchedEffect(shutterFlashTick) {
            if (shutterFlashTick > 0) {
                flashAlpha.snapTo(0.42f)
                flashAlpha.animateTo(0f, animationSpec = tween(durationMillis = 120))
            }
        }

        LaunchedEffect(focusTick) {
            if (focusTick > 0) {
                delay(1100L)
                focusPoint = null
            }
        }

        LaunchedEffect(shots.size) {
            if (shots.isNotEmpty()) {
                stripState.animateScrollToItem(shots.lastIndex)
            }
        }

        DisposableEffect(Unit) {
            onDispose { onRelease() }
        }

        Box(Modifier.fillMaxSize().background(Color.Black)) {
            if (hasPermission) {
                var previewW by remember { mutableIntStateOf(0) }
                var previewH by remember { mutableIntStateOf(0) }
                AndroidView(
                    factory = { ctx ->
                        TextureView(ctx).also { tv ->
                            onBindTextureView(tv)
                        }
                    },
                    modifier = Modifier
                        .fillMaxSize()
                        .pointerInput(cameraReady) {
                            detectTapGestures { offset ->
                                previewW = size.width
                                previewH = size.height
                                if (cameraReady && previewW > 0 && previewH > 0) {
                                    focusPoint = offset
                                    focusTick++
                                    onTapFocus(offset.x, offset.y, previewW.toFloat(), previewH.toFloat())
                                }
                            }
                        },
                )
            } else {
                Column(
                    modifier = Modifier
                        .align(Alignment.Center)
                        .padding(horizontal = 32.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    Icon(
                        Icons.Outlined.PhotoCamera,
                        contentDescription = null,
                        tint = Color.White.copy(alpha = 0.8f),
                        modifier = Modifier.size(48.dp),
                    )
                    Text(
                        stringResource(R.string.burst_camera_permission_denied),
                        color = Color.White,
                        style = MaterialTheme.typography.titleMedium,
                        textAlign = TextAlign.Center,
                    )
                    Button(onClick = onRequestPermission, shape = RoundedCornerShape(14.dp)) {
                        Text(stringResource(R.string.qr_scanner_grant_camera))
                    }
                }
            }

            // 快门瞬间闪白反馈
            if (flashAlpha.value > 0.001f) {
                Box(
                    Modifier
                        .fillMaxSize()
                        .background(Color.White.copy(alpha = flashAlpha.value)),
                )
            }

            // 点击对焦环
            focusPoint?.let { pt ->
                val ringPx = with(density) { 64.dp.toPx() }
                Box(
                    Modifier
                        .offset {
                            IntOffset(
                                (pt.x - ringPx / 2f).roundToInt(),
                                (pt.y - ringPx / 2f).roundToInt(),
                            )
                        }
                        .size(64.dp)
                        .border(1.8.dp, Color(0xFFFFD54F), CircleShape),
                )
            }

            // 顶部浮动栏：关闭、状态胶囊、闪光灯/前后摄切换
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(
                        Brush.verticalGradient(
                            listOf(Color.Black.copy(alpha = 0.62f), Color.Transparent),
                        ),
                    )
                    .statusBarsPadding()
                    .padding(horizontal = 14.dp, vertical = 12.dp)
                    .align(Alignment.TopCenter),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Surface(
                    shape = CircleShape,
                    color = Color.Black.copy(alpha = 0.45f),
                ) {
                    IconButton(onClick = onRequestClose) {
                        Icon(Icons.Outlined.Close, stringResource(R.string.close), tint = Color.White)
                    }
                }

                Surface(
                    shape = RoundedCornerShape(20.dp),
                    color = if (burstHolding) Color(0xFFE53935).copy(alpha = 0.88f) else Color.Black.copy(alpha = 0.52f),
                    border = BorderStroke(
                        1.dp,
                        if (burstHolding) Color.White.copy(alpha = 0.55f) else Color.White.copy(alpha = 0.18f),
                    ),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 7.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(7.dp),
                    ) {
                        if (burstHolding) {
                            Box(
                                Modifier
                                    .size(8.dp)
                                    .clip(CircleShape)
                                    .background(Color.White),
                            )
                        }
                        val pillText = when {
                            burstHolding -> stringResource(R.string.burst_camera_shooting, shots.size)
                            shots.isNotEmpty() -> stringResource(R.string.burst_camera_count, shots.size)
                            else -> stringResource(R.string.burst_camera_hint)
                        }
                        Text(
                            pillText,
                            color = Color.White,
                            style = MaterialTheme.typography.labelLarge,
                            fontWeight = FontWeight.Medium,
                        )
                    }
                }

                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (torchSupported) {
                        Surface(
                            shape = CircleShape,
                            color = if (torchOn) Color(0xFFFFD54F).copy(alpha = 0.28f) else Color.Black.copy(alpha = 0.45f),
                        ) {
                            IconButton(onClick = onToggleTorch) {
                                Icon(
                                    if (torchOn) Icons.Outlined.FlashOn else Icons.Outlined.FlashOff,
                                    stringResource(R.string.qr_scanner_torch),
                                    tint = if (torchOn) Color(0xFFFFD54F) else Color.White,
                                )
                            }
                        }
                    }
                    if (canSwitchCamera) {
                        Surface(
                            shape = CircleShape,
                            color = Color.Black.copy(alpha = 0.45f),
                        ) {
                            IconButton(onClick = onSwitchCamera) {
                                Icon(
                                    Icons.Outlined.Cameraswitch,
                                    stringResource(R.string.burst_camera_switch),
                                    tint = Color.White,
                                )
                            }
                        }
                    }
                }
            }

            // 底部控制托盘：实时缩略图胶片条 + 清空 / 快门 / 一键发送
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .align(Alignment.BottomCenter)
                    .background(
                        Brush.verticalGradient(
                            listOf(
                                Color.Transparent,
                                Color.Black.copy(alpha = 0.72f),
                                Color.Black.copy(alpha = 0.90f),
                            ),
                        ),
                    )
                    .navigationBarsPadding()
                    .padding(top = 18.dp, bottom = 18.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                AnimatedVisibility(
                    visible = shots.isNotEmpty(),
                    enter = fadeIn(),
                    exit = fadeOut(),
                ) {
                    LazyRow(
                        state = stripState,
                        contentPadding = PaddingValues(horizontal = 16.dp),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        itemsIndexed(shots, key = { _, item -> item.id }) { index, shot ->
                            Box(Modifier.size(62.dp)) {
                                Surface(
                                    shape = RoundedCornerShape(10.dp),
                                    border = BorderStroke(1.2.dp, Color.White.copy(alpha = 0.45f)),
                                    color = Color(0xFF1E1E1E),
                                    modifier = Modifier.fillMaxSize(),
                                ) {
                                    if (shot.thumb != null) {
                                        Image(
                                            bitmap = shot.thumb,
                                            contentDescription = null,
                                            contentScale = ContentScale.Crop,
                                            modifier = Modifier.fillMaxSize(),
                                        )
                                    } else {
                                        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                                            Icon(
                                                Icons.Outlined.PhotoCamera,
                                                null,
                                                tint = Color.White.copy(alpha = 0.4f),
                                                modifier = Modifier.size(22.dp),
                                            )
                                        }
                                    }
                                }
                                // 序号角标
                                Box(
                                    Modifier
                                        .align(Alignment.BottomStart)
                                        .padding(3.dp)
                                        .clip(RoundedCornerShape(5.dp))
                                        .background(Color.Black.copy(alpha = 0.65f))
                                        .padding(horizontal = 4.dp, vertical = 1.dp),
                                ) {
                                    Text(
                                        "${index + 1}",
                                        color = Color.White,
                                        style = MaterialTheme.typography.labelSmall,
                                    )
                                }
                                // 单张删除按钮
                                Box(
                                    Modifier
                                        .align(Alignment.TopEnd)
                                        .padding(2.dp)
                                        .size(20.dp)
                                        .clip(CircleShape)
                                        .background(Color.Black.copy(alpha = 0.72f))
                                        .clickable { onDeleteShot(shot) },
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Icon(
                                        Icons.Outlined.Close,
                                        stringResource(R.string.delete),
                                        tint = Color.White,
                                        modifier = Modifier.size(13.dp),
                                    )
                                }
                            }
                        }
                    }
                }

                // 底部主操作行：左侧清空、居中真·连拍快门、右侧批量发送
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 20.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                        if (shots.isNotEmpty() && !finishingSend) {
                            Surface(
                                onClick = onClearAll,
                                shape = CircleShape,
                                color = Color.White.copy(alpha = 0.14f),
                            ) {
                                Row(
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                                ) {
                                    Icon(
                                        Icons.Outlined.DeleteOutline,
                                        stringResource(R.string.burst_camera_clear),
                                        tint = Color.White,
                                        modifier = Modifier.size(18.dp),
                                    )
                                    Text(
                                        stringResource(R.string.burst_camera_clear),
                                        color = Color.White,
                                        style = MaterialTheme.typography.labelMedium,
                                    )
                                }
                            }
                        }
                    }

                    // 快门键：轻触即拍（0ms 响应），按住不放自动进入高速连拍
                    val innerSize by animateDpAsState(
                        targetValue = when {
                            burstHolding -> 52.dp
                            shutterPressed -> 56.dp
                            else -> 62.dp
                        },
                        label = "shutterSize",
                    )
                    val innerColor by animateColorAsState(
                        targetValue = when {
                            !hasPermission || !cameraReady || finishingSend -> Color.White.copy(alpha = 0.35f)
                            burstHolding -> Color(0xFFFF453A)
                            else -> Color.White
                        },
                        label = "shutterColor",
                    )
                    Box(
                        modifier = Modifier
                            .size(78.dp)
                            .clip(CircleShape)
                            .border(
                                width = 4.dp,
                                color = if (burstHolding) Color(0xFFFF453A) else Color.White,
                                shape = CircleShape,
                            )
                            .pointerInput(hasPermission, cameraReady, finishingSend) {
                                if (!hasPermission || !cameraReady || finishingSend) return@pointerInput
                                awaitEachGesture {
                                    awaitFirstDown(requireUnconsumed = false)
                                    shutterPressed = true
                                    var holdJob: Job? = null
                                    try {
                                        if (onCaptureShot()) {
                                            hostView.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                                        }
                                        holdJob = scope.launch {
                                            delay(HOLD_BURST_DELAY_MS)
                                            burstHolding = true
                                            var lastFireAt = 0L
                                            while (isActive && shutterPressed) {
                                                val now = System.currentTimeMillis()
                                                val wait = if (lastFireAt == 0L) 0L else HOLD_BURST_INTERVAL_MS - (now - lastFireAt)
                                                if (wait > 0L) delay(wait)
                                                if (!shutterPressed) break
                                                if (canCaptureMore()) {
                                                    if (onCaptureShot()) {
                                                        lastFireAt = System.currentTimeMillis()
                                                        hostView.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                                                    } else {
                                                        delay(40L)
                                                    }
                                                } else {
                                                    delay(45L)
                                                }
                                            }
                                        }
                                        waitForUpOrCancellation()
                                    } finally {
                                        shutterPressed = false
                                        burstHolding = false
                                        holdJob?.cancel()
                                    }
                                }
                            },
                        contentAlignment = Alignment.Center,
                    ) {
                        Box(
                            Modifier
                                .size(innerSize)
                                .clip(CircleShape)
                                .background(innerColor),
                        )
                    }

                    Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                        Button(
                            onClick = onSend,
                            enabled = shots.isNotEmpty() && !finishingSend,
                            shape = RoundedCornerShape(24.dp),
                            contentPadding = PaddingValues(horizontal = 14.dp, vertical = 10.dp),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = MaterialTheme.colorScheme.primary,
                                disabledContainerColor = Color.White.copy(alpha = 0.14f),
                                disabledContentColor = Color.White.copy(alpha = 0.4f),
                            ),
                        ) {
                            if (finishingSend) {
                                CircularProgressIndicator(
                                    modifier = Modifier.size(16.dp),
                                    strokeWidth = 2.dp,
                                    color = Color.White,
                                )
                            } else {
                                Icon(
                                    Icons.AutoMirrored.Outlined.Send,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp),
                                )
                                Spacer(Modifier.width(5.dp))
                                Text(
                                    stringResource(R.string.burst_camera_send, shots.size),
                                    style = MaterialTheme.typography.labelLarge,
                                    maxLines = 1,
                                )
                            }
                        }
                    }
                }
            }

            if (showDiscardConfirm) {
                AlertDialog(
                    onDismissRequest = onDismissDiscard,
                    title = { Text(stringResource(R.string.burst_camera_discard_title)) },
                    text = { Text(stringResource(R.string.burst_camera_discard_message, shots.size)) },
                    confirmButton = {
                        TextButton(onClick = onConfirmDiscard) {
                            Text(
                                stringResource(R.string.burst_camera_discard_confirm),
                                color = MaterialTheme.colorScheme.error,
                            )
                        }
                    },
                    dismissButton = {
                        TextButton(onClick = onDismissDiscard) {
                            Text(stringResource(R.string.burst_camera_keep_shooting))
                        }
                    },
                )
            }
        }
    }
}
