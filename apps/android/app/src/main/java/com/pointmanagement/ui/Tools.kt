package com.pointmanagement.ui

import android.Manifest
import android.content.pm.PackageManager
import android.os.SystemClock
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.OptIn
import androidx.camera.core.CameraSelector
import androidx.camera.core.ExperimentalGetImage
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.android.gms.tasks.Tasks
import com.google.mlkit.vision.barcode.BarcodeScannerOptions
import com.google.mlkit.vision.barcode.BarcodeScanning
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.common.InputImage
import com.pointmanagement.data.Controller
import com.pointmanagement.data.WriteChip
import java.util.concurrent.Executors

/**
 * Shows chip writer.
 * WriteChip(17) -> "Acerque el chip" screen
 */
@Composable
fun WriteChipScreen(chip: WriteChip, controller: Controller) {
    // Opened from a participant, the number is already there.
    var number by remember { mutableStateOf(chip.number?.toString() ?: "") }

    Column(
        Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Text("Grabar chip", style = MaterialTheme.typography.headlineSmall)
        // Read the carnet's QR, then hold the chip to the phone. The camera
        // is off while a card is loaded, so it cannot wander onto the next
        // card on the sheet and change whose code goes on the chip.
        val waitingForChip = chip.payload != null && !chip.done
        if (waitingForChip) {
            Column(
                Modifier.fillMaxWidth().height(240.dp),
                verticalArrangement = Arrangement.Center,
            ) {
                Text("#${chip.number}", fontSize = 56.sp, fontWeight = FontWeight.Bold)
                Text(chip.name ?: "", fontSize = 24.sp, fontWeight = FontWeight.SemiBold)
            }
        } else {
            QrScanner(
                onCode = { controller.loadTagFromQr(it) },
                modifier = Modifier.fillMaxWidth().height(240.dp),
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(
                value = number,
                onValueChange = { v -> number = v.filter(Char::isDigit).take(6) },
                label = { Text("Número") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                modifier = Modifier.weight(1f),
            )
            Button(
                enabled = number.isNotEmpty() && !chip.busy,
                onClick = { controller.loadTag(number.toInt()) },
            ) { Text("Buscar") }
        }
        Text(
            chip.status,
            fontSize = 20.sp,
            fontWeight = FontWeight.SemiBold,
            color = if (chip.done) Ok else MaterialTheme.colorScheme.onSurface,
        )
        if (waitingForChip) {
            OutlinedButton(
                enabled = !chip.busy,
                onClick = controller::resetWriteChip,
                modifier = Modifier.fillMaxWidth(),
            ) { Text("Leer otro carnet") }
        }
        OutlinedButton(onClick = controller::closeWriteChip, modifier = Modifier.fillMaxWidth()) {
            Text("Volver")
        }
    }
}

/** How long the same QR code is ignored after it was read. */
private const val SAME_CODE_PAUSE_MS = 3_000L

/**
 * Scans QR codes.
 * camera sees QR -> onCode("UAJ4...")
 */
@OptIn(ExperimentalGetImage::class)
@Composable
fun QrScanner(onCode: (String) -> Unit, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val latestOnCode by rememberUpdatedState(onCode)

    var granted by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED,
        )
    }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted = it }
    LaunchedEffect(Unit) { if (!granted) ask.launch(Manifest.permission.CAMERA) }

    if (!granted) {
        Text("Permita usar la cámara.", Modifier.padding(16.dp))
        return
    }

    // Frames are handed over, decoded and released on their own thread: on
    // the main thread they arrive many times a second and leave taps on the
    // screen waiting.
    val analysisThread = remember { Executors.newSingleThreadExecutor() }
    val reader = remember {
        BarcodeScanning.getClient(
            BarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build(),
        )
    }

    AndroidView(
        // The preview is cropped to fill its box; without the clip it can
        // spill over the buttons around it.
        modifier = modifier.clipToBounds(),
        factory = { ctx ->
            val view = PreviewView(ctx).apply {
                // A TextureView, drawn with the rest of the screen. The default
                // SurfaceView is its own layer, which many phones do not clip,
                // so it covered the Chip / QR / Número switch above it.
                implementationMode = PreviewView.ImplementationMode.COMPATIBLE
            }
            val future = ProcessCameraProvider.getInstance(ctx)
            future.addListener({
                val provider = future.get()
                val preview = Preview.Builder().build().also { it.setSurfaceProvider(view.surfaceProvider) }
                var last: String? = null
                var lastAt = 0L
                val analysis = ImageAnalysis.Builder()
                    .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                    .build()
                analysis.setAnalyzer(analysisThread) { frame ->
                    frame.use {
                        val media = frame.image ?: return@setAnalyzer
                        val input = InputImage.fromMediaImage(media, frame.imageInfo.rotationDegrees)
                        // Waiting here keeps one frame in hand at a time; newer
                        // ones replace each other until this one is released.
                        val codes = runCatching { Tasks.await(reader.process(input)) }.getOrNull()
                        // Exactly one code in view. With two cards in the frame
                        // (a sheet of four, a row of shirts) neither is read,
                        // rather than whichever the decoder happened to list first.
                        val value = codes?.singleOrNull()?.rawValue ?: return@setAnalyzer
                        val now = SystemClock.elapsedRealtime()
                        if (value != last || now - lastAt > SAME_CODE_PAUSE_MS) {
                            last = value
                            lastAt = now
                            latestOnCode(value)
                        }
                    }
                }
                provider.unbindAll()
                provider.bindToLifecycle(lifecycleOwner, CameraSelector.DEFAULT_BACK_CAMERA, preview, analysis)
            }, ContextCompat.getMainExecutor(ctx))
            view
        },
    )

    DisposableEffect(Unit) {
        onDispose {
            runCatching { ProcessCameraProvider.getInstance(context).get().unbindAll() }
            reader.close()
            analysisThread.shutdown()
        }
    }
}
