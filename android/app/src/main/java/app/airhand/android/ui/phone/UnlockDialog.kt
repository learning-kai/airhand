package app.airhand.android.ui.phone

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import app.airhand.android.ui.YunshuSwitch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import app.airhand.android.AirhandApp
import app.airhand.android.R
import app.airhand.android.data.UnlockMethod
import app.airhand.android.data.UnlockVault

/**
 * Windows 和 Mac 锁屏解锁配置对话框（支持首页「我的设备」与会话内复用）。
 *
 * 按设备保存 Windows PIN 或系统登录密码（经 AndroidKeyStore AES-256-GCM 加密并绑定对端 hostKey），
 * 并自行开关「连接时自动解锁」与「输入后自动按 Enter 提交」。
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun DesktopUnlockDialog(
    code: String,
    mac: Boolean,
    deviceTitle: String,
    hostKey: String?,
    initialAutoUnlock: Boolean,
    initialAutoSubmit: Boolean,
    initialMethod: UnlockMethod = UnlockMethod.AUTO,
    hasSavedCredential: Boolean,
    onDismiss: () -> Unit,
    onSaved: (hasCredential: Boolean, autoUnlock: Boolean) -> Unit = { _, _ -> },
) {
    val app = AirhandApp.instance
    var secret by remember(code, hostKey) { mutableStateOf("") }
    var visible by remember(code, hostKey) { mutableStateOf(false) }
    var autoUnlock by remember(code, hostKey, initialAutoUnlock) { mutableStateOf(initialAutoUnlock) }
    var autoSubmit by remember(code, hostKey, initialAutoSubmit) { mutableStateOf(initialAutoSubmit) }
    var method by remember(code, hostKey, initialMethod) { mutableStateOf(if (mac) UnlockMethod.PASSWORD else initialMethod) }
    var savedCred by remember(code, hostKey, hasSavedCredential) { mutableStateOf(hasSavedCredential) }
    var errorText by remember(code, hostKey) { mutableStateOf<String?>(null) }

    val canStore = !hostKey.isNullOrBlank()
    val hasAnySecret = savedCred || secret.isNotEmpty()
    val tooLongMsg = stringResource(R.string.win_unlock_secret_too_long)
    val saveFailedMsg = stringResource(R.string.win_unlock_save_failed)

    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Column {
                Text(stringResource(if (mac) R.string.mac_unlock_title else R.string.win_unlock_title))
                if (deviceTitle.isNotBlank()) {
                    Text(
                        deviceTitle,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                Text(
                    stringResource(if (mac) R.string.mac_unlock_desc else R.string.win_unlock_desc),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(12.dp))
                if (!canStore) {
                    Text(
                        stringResource(R.string.win_unlock_need_connect_first),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.error,
                    )
                } else {
                    OutlinedTextField(
                        value = secret,
                        onValueChange = {
                            secret = it
                            errorText = null
                        },
                        singleLine = true,
                        label = { Text(stringResource(if (mac) R.string.mac_unlock_secret_hint else R.string.win_unlock_secret_label)) },
                        placeholder = {
                            Text(
                                stringResource(
                                    if (savedCred) R.string.win_unlock_secret_saved_hint
                                    else if (mac) R.string.mac_unlock_secret_hint else R.string.win_unlock_secret_hint,
                                ),
                            )
                        },
                        visualTransformation = if (visible) VisualTransformation.None else PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Password,
                            autoCorrectEnabled = false,
                        ),
                        trailingIcon = {
                            IconButton(onClick = { visible = !visible }) {
                                Icon(
                                    if (visible) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                                    contentDescription = stringResource(
                                        if (visible) R.string.win_unlock_hide_secret else R.string.win_unlock_show_secret,
                                    ),
                                )
                            }
                        },
                        isError = errorText != null,
                        supportingText = errorText?.let { err -> { Text(err) } },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Spacer(Modifier.height(12.dp))
                    if (!mac) {
                        Text(
                            stringResource(R.string.win_unlock_method_label),
                            style = MaterialTheme.typography.bodyMedium,
                            color = if (hasAnySecret) MaterialTheme.colorScheme.onSurface
                            else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.45f),
                        )
                        Spacer(Modifier.height(4.dp))
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            UnlockMethod.entries.forEach { m ->
                                FilterChip(
                                    selected = method == m,
                                    enabled = hasAnySecret,
                                    onClick = { method = m },
                                    label = {
                                        Text(
                                            stringResource(
                                                when (m) {
                                                    UnlockMethod.AUTO -> R.string.win_unlock_method_auto
                                                    UnlockMethod.PIN -> R.string.win_unlock_method_pin
                                                    UnlockMethod.PASSWORD -> R.string.win_unlock_method_password
                                                },
                                            ),
                                        )
                                    },
                                )
                            }
                        }
                        Text(
                            stringResource(R.string.win_unlock_method_desc),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = if (hasAnySecret) 1f else 0.45f),
                        )
                    }
                    Spacer(Modifier.height(10.dp))
                    DialogToggleRow(
                        title = stringResource(R.string.win_unlock_auto_toggle),
                        desc = stringResource(R.string.win_unlock_auto_toggle_desc),
                        checked = autoUnlock && hasAnySecret,
                        enabled = hasAnySecret,
                        onCheckedChange = { autoUnlock = it },
                    )
                    Spacer(Modifier.height(8.dp))
                    DialogToggleRow(
                        title = stringResource(R.string.win_unlock_submit_toggle),
                        desc = stringResource(if (mac) R.string.mac_unlock_submit_toggle_desc else R.string.win_unlock_submit_toggle_desc),
                        checked = autoSubmit,
                        enabled = hasAnySecret,
                        onCheckedChange = { autoSubmit = it },
                    )
                    if (savedCred) {
                        Spacer(Modifier.height(8.dp))
                        TextButton(
                            onClick = {
                                app.unlockVault.remove(code)
                                app.devices.setUnlockOptions(
                                    code,
                                    autoUnlock = false,
                                    unlockAutoSubmit = autoSubmit,
                                    unlockMethod = method,
                                )
                                savedCred = false
                                autoUnlock = false
                                secret = ""
                                onSaved(false, false)
                            },
                        ) {
                            Text(
                                stringResource(R.string.win_unlock_clear),
                                color = MaterialTheme.colorScheme.error,
                            )
                        }
                    }
                }
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) }
        },
        confirmButton = {
            TextButton(
                enabled = canStore,
                onClick = {
                    val hk = hostKey ?: return@TextButton
                    if (secret.toByteArray(Charsets.UTF_8).size > UnlockVault.MAX_SECRET_BYTES) {
                        errorText = tooLongMsg
                        return@TextButton
                    }
                    var nowHasCred = savedCred
                    if (secret.isNotEmpty()) {
                        if (!app.unlockVault.save(code, hk, secret)) {
                            errorText = saveFailedMsg
                            return@TextButton
                        }
                        nowHasCred = true
                    }
                    val finalAuto = autoUnlock && nowHasCred
                    app.devices.setUnlockOptions(
                        code,
                        autoUnlock = finalAuto,
                        unlockAutoSubmit = autoSubmit,
                        unlockMethod = method,
                        hostKey = hk,
                        hostName = deviceTitle,
                        hostOs = if (mac) "macOS" else "Windows",
                    )
                    onSaved(nowHasCred, finalAuto)
                    onDismiss()
                },
            ) {
                Text(stringResource(R.string.save))
            }
        },
    )
}

@Composable
private fun DialogToggleRow(
    title: String,
    desc: String,
    checked: Boolean,
    enabled: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(enabled = enabled) { onCheckedChange(!checked) }
            .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(
                title,
                style = MaterialTheme.typography.bodyMedium,
                color = if (enabled) MaterialTheme.colorScheme.onSurface
                else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.45f),
            )
            Text(
                desc,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = if (enabled) 1f else 0.45f),
            )
        }
        Spacer(Modifier.width(12.dp))
        YunshuSwitch(checked = checked, onCheckedChange = onCheckedChange, enabled = enabled)
    }
}
