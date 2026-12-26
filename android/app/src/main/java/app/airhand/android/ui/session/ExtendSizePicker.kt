package app.airhand.android.ui.session

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.airhand.android.R
import app.airhand.android.controller.RemoteSession
import app.airhand.android.core.OsKind
import app.airhand.android.core.VirtualDisplaySpec

private val sizesByRatio = linkedMapOf(
    "16:9" to listOf(1280 to 720, 1920 to 1080, 2560 to 1440, 3840 to 2160),
    "16:10" to listOf(1920 to 1200, 2560 to 1600, 3200 to 2000),
    "3:2" to listOf(1920 to 1280, 2160 to 1440, 2880 to 1920),
    "4:3" to listOf(1600 to 1200, 2048 to 1536, 2560 to 1920),
    "20:9" to listOf(1600 to 720, 2400 to 1080, 2560 to 1152),
    "21:9" to listOf(2520 to 1080, 3360 to 1440),
)

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ScreenMarginPicker(session: RemoteSession) {
    val current by session.extraMarginPercent.collectAsState()
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp)) {
        Text(stringResource(R.string.screen_margin), style = MaterialTheme.typography.titleSmall)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (percent in listOf(0, 4, 8)) {
                FilterChip(
                    selected = current == percent,
                    onClick = { session.extraMarginPercent.value = percent },
                    label = { Text(if (percent == 0) stringResource(R.string.screen_margin_auto) else "+$percent%") },
                )
            }
        }
    }
}

/** 副屏模式和远控菜单共用。编辑数值期间只在点击应用时调整虚拟显示器。 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ExtendSizePicker(session: RemoteSession, os: OsKind) {
    val spec by session.extendSpec.collectAsState()
    val state by session.extendState.collectAsState()
    val startOnApply = state?.usable == true && state?.active == false && !session.monitorMode
    val window by session.windowPixels.collectAsState()
    val follow by session.followScreen.collectAsState()
    val rotate by session.rotateExtend.collectAsState()
    val (w, h) = window ?: (spec.width to spec.height)
    val hz = if (os == OsKind.MAC) 60 else spec.hz
    val auto = VirtualDisplaySpec.matchScreen(w, h, hz, os == OsKind.MAC && spec.hidpi)
    val focus = LocalFocusManager.current
    var manual by remember(session, follow) { mutableStateOf(!follow) }
    fun choose(width: Int, height: Int) {
        focus.clearFocus()
        session.chooseExtendSize(auto.copy(width = width, height = height), follow = false)
    }
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 4.dp)) {
        Text(
            stringResource(R.string.extend_resolution),
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.primary,
        )
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(
                selected = !manual,
                onClick = {
                    focus.clearFocus()
                    manual = false
                    session.chooseExtendSize(auto, follow = true)
                },
                label = { Text(stringResource(R.string.extend_follow_screen, auto.width, auto.height)) },
            )
            FilterChip(
                selected = manual,
                onClick = { manual = true },
                label = { Text(stringResource(R.string.extend_manual)) },
            )
            if (os == OsKind.MAC) {
                FilterChip(
                    selected = spec.hidpi,
                    onClick = { session.setExtendSpec(spec.copy(hidpi = !spec.hidpi)) },
                    label = { Text(stringResource(R.string.extend_hidpi)) },
                )
            }
        }
        if (manual) {
            val portrait = spec.height > spec.width
            val long = maxOf(spec.width, spec.height)
            val short = minOf(spec.width, spec.height)
            var ratio by remember(long, short) {
                mutableStateOf(sizesByRatio.keys.minBy { key ->
                    val (x, y) = sizesByRatio.getValue(key).first()
                    kotlin.math.abs(x.toDouble() / y - long.toDouble() / short)
                })
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                sizesByRatio.keys.forEach { key ->
                    FilterChip(
                        selected = ratio == key,
                        onClick = {
                            ratio = key
                            val (x, y) = sizesByRatio.getValue(key).minBy { kotlin.math.abs(it.second - short) }
                            if (portrait) choose(y, x) else choose(x, y)
                        },
                        label = { Text(if (portrait) key.split(':').reversed().joinToString(":") else key) },
                    )
                }
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                sizesByRatio.getValue(ratio).forEach { (x, y) ->
                    val (width, height) = if (portrait) y to x else x to y
                    FilterChip(
                        selected = spec.width == width && spec.height == height,
                        onClick = { choose(width, height) },
                        label = { Text("${width}×$height") },
                    )
                }
            }
            var width by remember(spec.width, spec.height) { mutableStateOf(spec.width.toString()) }
            var height by remember(spec.width, spec.height) { mutableStateOf(spec.height.toString()) }
            val requestedW = width.toIntOrNull() ?: 0
            val requestedH = height.toIntOrNull() ?: 0
            val valid = VirtualDisplaySpec.validSide(requestedW) && VirtualDisplaySpec.validSide(requestedH)
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OutlinedTextField(
                    value = width,
                    onValueChange = { if (it.length <= 4 && it.all(Char::isDigit)) width = it },
                    label = { Text(stringResource(R.string.extend_width)) },
                    modifier = Modifier.weight(1f),
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                )
                Text("×")
                OutlinedTextField(
                    value = height,
                    onValueChange = { if (it.length <= 4 && it.all(Char::isDigit)) height = it },
                    label = { Text(stringResource(R.string.extend_height)) },
                    modifier = Modifier.weight(1f),
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                )
                Button(
                    onClick = {
                        choose(requestedW, requestedH)
                        if (startOnApply) session.startSelectedDisplay()
                    },
                    enabled = valid,
                ) {
                    Text(stringResource(if (startOnApply) R.string.extend_apply_start else R.string.extend_apply))
                }
            }
            if (!valid) {
                Text(stringResource(R.string.extend_size_hint), color = MaterialTheme.colorScheme.error,
                    style = MaterialTheme.typography.bodySmall)
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = rotate,
                    onClick = {
                        session.rotateExtend.value = !rotate
                        choose(spec.width, spec.height)
                    },
                    label = { Text(stringResource(R.string.extend_rotate_auto)) },
                )
                FilterChip(
                    selected = false,
                    onClick = { choose(spec.height, spec.width) },
                    label = { Text(stringResource(R.string.extend_swap_orientation)) },
                )
            }
        }
    }
}
