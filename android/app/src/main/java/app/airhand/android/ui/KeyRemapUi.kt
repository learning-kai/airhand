package app.airhand.android.ui

import android.view.KeyEvent
import android.view.Window
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import app.airhand.android.R
import app.airhand.android.data.KeyRemapRule
import app.airhand.android.data.KeyRemaps
import app.airhand.android.data.Settings
import app.airhand.android.ui.theme.Mono
import java.lang.reflect.InvocationTargetException
import java.lang.reflect.Proxy

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun AutoKeyboardChoice(settings: Settings, onUpdate: ((Settings) -> Settings) -> Unit) {
    if (!settings.autoShowKeyboard) return
    FlowRow(Modifier.fillMaxWidth().padding(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        FilterChip(
            selected = !settings.autoUseVirtualKeyboard,
            onClick = { onUpdate { it.copy(autoUseVirtualKeyboard = false) } },
            label = { Text(stringResource(R.string.vi_ime)) },
        )
        FilterChip(
            selected = settings.autoUseVirtualKeyboard,
            onClick = { onUpdate { it.copy(autoUseVirtualKeyboard = true) } },
            label = { Text(stringResource(R.string.vi_keyboard)) },
        )
    }
}

/**
 * 外接物理键盘的底层按键映射管理区块，复用于首页「设置 → 键盘与输入」和会话菜单「键盘与输入」。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun KeyRemapSection(
    settings: Settings,
    onUpdate: ((Settings) -> Settings) -> Unit,
    horizontalPadding: Int = 20,
) {
    var showRecorder by remember { mutableStateOf(false) }

    ListItem(
        headlineContent = { Text(stringResource(R.string.capture_physical_esc)) },
        supportingContent = { Text(stringResource(R.string.capture_physical_esc_desc)) },
        trailingContent = {
            YunshuSwitch(
                checked = settings.capturePhysicalEsc,
                onCheckedChange = { v -> onUpdate { it.copy(capturePhysicalEsc = v) } },
            )
        },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onUpdate { it.copy(capturePhysicalEsc = !settings.capturePhysicalEsc) } }
            .padding(horizontal = (horizontalPadding - 12).coerceAtLeast(4).dp),
    )

    Column(Modifier.fillMaxWidth().padding(horizontal = horizontalPadding.dp)) {
        Text(
            stringResource(R.string.key_remap_presets),
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(top = 6.dp, bottom = 6.dp),
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            KeyRemaps.PRESETS.forEach { preset ->
                val active = KeyRemaps.isPresetActive(settings.keyRemaps, preset)
                FilterChip(
                    selected = active,
                    onClick = {
                        onUpdate { it.copy(keyRemaps = KeyRemaps.togglePreset(it.keyRemaps, preset)) }
                    },
                    label = { Text("${preset.displaySource()} → ${preset.displayTarget()}") },
                )
            }
        }

        Spacer(Modifier.height(10.dp))

        if (settings.keyRemaps.isEmpty()) {
            Text(
                stringResource(R.string.key_remap_empty),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(vertical = 4.dp),
            )
        } else {
            Text(
                stringResource(R.string.key_remap_active),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(bottom = 6.dp),
            )
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                settings.keyRemaps.forEachIndexed { idx, rule ->
                    KeyRemapRuleRow(
                        rule = rule,
                        onDelete = {
                            onUpdate { st ->
                                st.copy(keyRemaps = st.keyRemaps.filterIndexed { i, _ -> i != idx })
                            }
                        },
                    )
                }
            }
        }

        Spacer(Modifier.height(10.dp))

        OutlinedButton(
            onClick = { showRecorder = true },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Icon(Icons.Outlined.Add, null, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(6.dp))
            Text(stringResource(R.string.key_remap_add))
        }

        Spacer(Modifier.height(6.dp))
        Text(
            stringResource(R.string.key_remap_win_hint),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }

    if (showRecorder) {
        KeyRemapRecorderDialog(
            onDismiss = { showRecorder = false },
            onSave = { rule ->
                showRecorder = false
                onUpdate { it.copy(keyRemaps = KeyRemaps.upsert(it.keyRemaps, rule)) }
            },
        )
    }
}

@Composable
private fun KeyRemapRuleRow(rule: KeyRemapRule, onDelete: () -> Unit) {
    val c = MaterialTheme.colorScheme
    Surface(
        shape = RoundedCornerShape(12.dp),
        color = c.surfaceContainerHigh,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            Modifier.padding(start = 14.dp, end = 6.dp, top = 8.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(
                    "${rule.displaySource()}  →  ${rule.displayTarget()}",
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = FontWeight.Medium,
                )
                val detail = buildList {
                    if (rule.scanCode > 0) add("SC ${rule.scanCode}")
                    if (rule.keyCode > 0) add("KC ${rule.keyCode}")
                    add(
                        stringResource(
                            if (rule.targets.size > 1) R.string.key_remap_mode_combo else R.string.key_remap_mode_hold,
                        ),
                    )
                }.joinToString(" · ")
                Text(
                    detail,
                    style = MaterialTheme.typography.bodySmall,
                    color = c.onSurfaceVariant,
                )
            }
            IconButton(onClick = onDelete) {
                Icon(Icons.Outlined.DeleteOutline, stringResource(R.string.delete), tint = c.onSurfaceVariant)
            }
        }
    }
}

private data class CapturedKey(val scanCode: Int, val keyCode: Int, val label: String)

private val QUICK_SOURCES = listOf(
    CapturedKey(0, KeyEvent.KEYCODE_CAPS_LOCK, "CapsLock"),
    CapturedKey(0, KeyEvent.KEYCODE_ALT_RIGHT, "Right Alt"),
    CapturedKey(0, KeyEvent.KEYCODE_CTRL_RIGHT, "Right Ctrl"),
    CapturedKey(0, KeyEvent.KEYCODE_GRAVE, "` (~)"),
    CapturedKey(KeyRemaps.LINUX_KEY_ESC, KeyEvent.KEYCODE_BACK, "Esc (Back)"),
    CapturedKey(0, KeyEvent.KEYCODE_SEARCH, "Search"),
    CapturedKey(0, KeyEvent.KEYCODE_MENU, "Menu"),
)

private val RECORDER_IGNORED_KEYS = setOf(
    KeyEvent.KEYCODE_VOLUME_UP,
    KeyEvent.KEYCODE_VOLUME_DOWN,
    KeyEvent.KEYCODE_VOLUME_MUTE,
    KeyEvent.KEYCODE_POWER,
    KeyEvent.KEYCODE_HOME,
    KeyEvent.KEYCODE_APP_SWITCH,
)

/**
 * 实时底层按键录制与目标选择对话框。
 *
 * 在 Dialog 的 Window.Callback 最底层拦截 `dispatchKeyEvent`，因此即便按下被系统当作返回键的 Esc
 * 或 `KEYCODE_UNKNOWN` 自定义键，也能直接拿到原始 Linux `scanCode` 与 `keyCode` 而不会关闭对话框。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun KeyRemapRecorderDialog(
    onDismiss: () -> Unit,
    onSave: (KeyRemapRule) -> Unit,
) {
    var captured by remember { mutableStateOf<CapturedKey?>(null) }
    var selectedTargets by remember { mutableStateOf<List<String>>(listOf("Escape")) }

    fun handleKeyEvent(ev: KeyEvent): Boolean {
        if (ev.keyCode in RECORDER_IGNORED_KEYS) return false
        val isHardware = ev.device?.isVirtual == false || ev.scanCode > 0
        if (!isHardware) return false
        if (ev.action == KeyEvent.ACTION_DOWN && ev.repeatCount == 0) {
            val sc = ev.scanCode.coerceAtLeast(0)
            val kc = ev.keyCode.coerceAtLeast(0)
            if (sc > 0 || kc > 0) {
                captured = CapturedKey(sc, kc, KeyRemaps.describeSource(sc, kc))
            }
            return true
        }
        return ev.action == KeyEvent.ACTION_DOWN || ev.action == KeyEvent.ACTION_UP
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(dismissOnBackPress = false, dismissOnClickOutside = false),
        title = { Text(stringResource(R.string.key_remap_dialog_title)) },
        text = {
            val dialogWindow = (LocalView.current.parent as? DialogWindowProvider)?.window
            DisposableEffect(dialogWindow) {
                val w = dialogWindow
                val prev = w?.callback
                val proxy = if (w != null && prev != null) wrapWindowCallback(prev, ::handleKeyEvent) else null
                if (w != null && proxy != null) {
                    w.callback = proxy
                }
                onDispose {
                    if (w != null && prev != null && w.callback === proxy) {
                        w.callback = prev
                    }
                }
            }

            Column(
                Modifier
                    .fillMaxWidth()
                    .heightIn(max = 460.dp)
                    .verticalScroll(rememberScrollState())
                    .onPreviewKeyEvent { handleKeyEvent(it.nativeKeyEvent) },
            ) {
                // 步骤 1：按下外接键盘物理键录制
                Text(
                    stringResource(R.string.key_remap_step_source),
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.primary,
                )
                Spacer(Modifier.height(6.dp))
                val c = MaterialTheme.colorScheme
                val src = captured
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = if (src != null) c.primaryContainer.copy(alpha = 0.45f) else c.surfaceContainerHighest,
                    border = BorderStroke(1.5.dp, if (src != null) c.primary else c.outlineVariant),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            Icons.Outlined.Keyboard,
                            null,
                            tint = if (src != null) c.primary else c.onSurfaceVariant,
                            modifier = Modifier.size(22.dp),
                        )
                        Spacer(Modifier.width(10.dp))
                        Column(Modifier.weight(1f)) {
                            if (src == null) {
                                Text(
                                    stringResource(R.string.key_remap_press_prompt),
                                    style = MaterialTheme.typography.bodyMedium,
                                    fontWeight = FontWeight.Medium,
                                )
                                Text(
                                    stringResource(R.string.key_remap_press_hint),
                                    style = MaterialTheme.typography.bodySmall,
                                    color = c.onSurfaceVariant,
                                )
                            } else {
                                Text(
                                    stringResource(R.string.key_remap_captured, src.label),
                                    style = MaterialTheme.typography.bodyMedium,
                                    fontWeight = FontWeight.SemiBold,
                                    color = c.primary,
                                )
                                Text(
                                    "scanCode=${src.scanCode} · keyCode=${src.keyCode}",
                                    style = MaterialTheme.typography.bodySmall,
                                    fontFamily = Mono,
                                    color = c.onSurfaceVariant,
                                )
                            }
                        }
                    }
                }

                Spacer(Modifier.height(8.dp))
                Text(
                    stringResource(R.string.key_remap_or_pick_source),
                    style = MaterialTheme.typography.bodySmall,
                    color = c.onSurfaceVariant,
                )
                Spacer(Modifier.height(4.dp))
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    QUICK_SOURCES.forEach { q ->
                        val picked = captured?.scanCode == q.scanCode && captured?.keyCode == q.keyCode
                        FilterChip(
                            selected = picked,
                            onClick = { captured = q },
                            label = { Text(q.label) },
                        )
                    }
                }

                Spacer(Modifier.height(14.dp))

                // 步骤 2：选择目标键或组合键
                Text(
                    stringResource(R.string.key_remap_step_target),
                    style = MaterialTheme.typography.labelLarge,
                    color = c.primary,
                )
                Spacer(Modifier.height(6.dp))

                KeyRemaps.TargetGroup.entries.forEach { group ->
                    val groupTitle = stringResource(
                        when (group) {
                            KeyRemaps.TargetGroup.ESSENTIAL -> R.string.key_remap_group_essential
                            KeyRemaps.TargetGroup.MODIFIERS -> R.string.key_remap_group_modifiers
                            KeyRemaps.TargetGroup.COMBOS -> R.string.key_remap_group_combos
                            KeyRemaps.TargetGroup.NAVIGATION -> R.string.key_remap_group_nav
                            KeyRemaps.TargetGroup.FUNCTION -> R.string.key_remap_group_function
                        },
                    )
                    Text(
                        groupTitle,
                        style = MaterialTheme.typography.labelMedium,
                        color = c.onSurfaceVariant,
                        modifier = Modifier.padding(top = 6.dp, bottom = 4.dp),
                    )
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        KeyRemaps.TARGETS.filter { it.group == group }.forEach { opt ->
                            FilterChip(
                                selected = selectedTargets == opt.targets,
                                onClick = { selectedTargets = opt.targets },
                                label = { Text(opt.label) },
                            )
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = captured != null && selectedTargets.isNotEmpty(),
                onClick = {
                    val src = captured ?: return@TextButton
                    onSave(
                        KeyRemapRule(
                            scanCode = src.scanCode,
                            keyCode = src.keyCode,
                            sourceLabel = src.label,
                            targets = selectedTargets,
                        ),
                    )
                },
            ) {
                Text(stringResource(R.string.save))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.cancel))
            }
        },
    )
}

/**
 * 用动态代理包一层 `Window.Callback`，在任何 Android API 版本上都能安全截获 `dispatchKeyEvent`
 * 且不会触发高版本接口方法的 `NewApi` Lint 报错。
 */
private fun wrapWindowCallback(
    base: Window.Callback,
    onKey: (KeyEvent) -> Boolean,
): Window.Callback = Proxy.newProxyInstance(
    Window.Callback::class.java.classLoader,
    arrayOf(Window.Callback::class.java),
) { _, method, args ->
    if (method.name == "dispatchKeyEvent" && args?.size == 1) {
        val ev = args[0] as? KeyEvent
        if (ev != null && onKey(ev)) return@newProxyInstance true
    }
    try {
        if (args == null) method.invoke(base) else method.invoke(base, *args)
    } catch (e: InvocationTargetException) {
        throw e.targetException
    }
} as Window.Callback
