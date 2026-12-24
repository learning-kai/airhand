package app.airhand.android.ui.session

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.KeyboardArrowDown
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Mouse
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.constrainHeight
import androidx.compose.ui.unit.constrainWidth
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.airhand.android.R
import app.airhand.android.controller.Input
import app.airhand.android.controller.RemoteSession
import app.airhand.android.core.OsKind
import app.airhand.android.core.SystemAction
import app.airhand.android.data.Settings
import kotlin.math.hypot
import kotlin.math.roundToInt
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
internal fun VirtualControls(
    session: RemoteSession,
    os: OsKind,
    actions: List<SystemAction>,
    page: Int,
    onPage: (Int) -> Unit,
    onClose: () -> Unit,
    onIme: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val height = LocalConfiguration.current.screenHeightDp
    val compact = height < 520
    val keyHeight = ((height * 0.63f - 96f) / 6f).coerceIn(23f, 44f).dp
    val bar = if (compact) 28.dp else 38.dp
    Surface(
        modifier.fillMaxWidth(), shape = RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp),
        tonalElevation = 4.dp, shadowElevation = 8.dp,
    ) {
        Column(
            Modifier.navigationBarsPadding().padding(horizontal = 6.dp, vertical = 5.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            KeyRow {
                Text(
                    stringResource(R.string.vi_keyboard),
                    modifier = Modifier.weight(1.7f).heightIn(max = bar).padding(horizontal = 6.dp).fitKeyLabel(),
                    style = MaterialTheme.typography.labelLarge,
                    maxLines = 1,
                    softWrap = false,
                )
                PadKey(stringResource(R.string.vi_ime), bar, ratio = 1.4f, onTap = onIme)
                PadKey("×", bar, ratio = .55f, description = stringResource(R.string.hide_keyboard), onTap = onClose)
            }
            KeyboardKeys(session, os, actions, keyHeight, bar, page, onPage)
        }
    }
}

@Composable
private fun KeyRow(modifier: Modifier = Modifier, content: @Composable RowScope.() -> Unit) {
    Row(modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(3.dp),
        verticalAlignment = Alignment.CenterVertically, content = content)
}

// Keep the full touch target. Scale just the legend if a fixed key is too narrow or short.
private fun Modifier.fitKeyLabel() = layout { measurable, constraints ->
    val text = measurable.measure(Constraints())
    val width = constraints.constrainWidth(text.width)
    val height = constraints.constrainHeight(text.height)
    layout(width, height) {
        val x = (width - text.width) / 2
        val y = (height - text.height) / 2
        if (text.width <= width && text.height <= height) {
            text.place(x, y)
        } else {
            val scale = minOf(width.toFloat() / text.width, height.toFloat() / text.height)
            text.placeWithLayer(x, y) {
                scaleX = scale
                scaleY = scale
            }
        }
    }
}

@Composable
private fun RowScope.PadKey(
    label: String,
    height: Dp,
    ratio: Float = 1f,
    active: Boolean = false,
    description: String = label,
    onTap: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Box(
        Modifier.weight(ratio).height(height).clip(RoundedCornerShape(8.dp))
            .background(if (active) colors.primary else colors.surfaceContainerHighest)
            .semantics {
                contentDescription = description
                selected = active
            }
            .clickable(role = Role.Button, onClick = onTap),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label, maxLines = 1, softWrap = false,
            modifier = Modifier.padding(horizontal = 2.dp).fitKeyLabel(),
            color = if (active) colors.onPrimary else colors.onSurface,
            fontWeight = FontWeight.Medium,
            fontSize = when {
                label.length == 1 -> 16.sp
                label.length >= 5 -> 11.sp
                else -> 12.sp
            },
        )
    }
}

@Composable
private fun RowScope.ShortcutKey(label: String, keys: String? = null, onTap: () -> Unit) {
    Column(
        Modifier.weight(1f).fillMaxHeight().heightIn(min = 42.dp)
            .clip(RoundedCornerShape(8.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest)
            .clickable(role = Role.Button, onClick = onTap)
            .padding(horizontal = 6.dp, vertical = 5.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Text(label, fontSize = 12.sp, lineHeight = 15.sp, fontWeight = FontWeight.Medium, textAlign = TextAlign.Center)
        if (keys != null) {
            Text(
                keys, fontSize = 11.sp, lineHeight = 14.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center,
            )
        }
    }
}

@Composable
private fun KeyboardKeys(
    session: RemoteSession, os: OsKind, actions: List<SystemAction>, height: Dp, bar: Dp, page: Int, onPage: (Int) -> Unit,
) {
    var mods by remember(session) { mutableStateOf(VirtualModifiers()) }
    val shortcuts = remember(os) { combos(os) }
    val nativeShot = SystemAction.SCREENSHOT in actions
    val hasShortcuts = shortcuts.isNotEmpty() || actions.isNotEmpty()
    val shortcutPage = VirtualKeys.rows.size
    val activePage = when {
        page in VirtualKeys.rows.indices -> page
        page == shortcutPage && hasShortcuts -> shortcutPage
        else -> 0
    }
    KeyRow {
        listOf(R.string.vi_main, R.string.vi_symbols, R.string.vi_fn, R.string.vi_num).forEachIndexed { i, label ->
            PadKey(stringResource(label), bar, active = activePage == i, ratio = if (label == R.string.vi_fn) 1.55f else 1f) {
                onPage(i)
            }
        }
        if (hasShortcuts) {
            PadKey(stringResource(R.string.vi_combos), bar, active = activePage == shortcutPage, ratio = 1.55f) {
                mods = VirtualModifiers()
                onPage(shortcutPage)
            }
        }
        if (nativeShot || shortcuts.isNotEmpty()) {
            val description = if (nativeShot) actionLabel(SystemAction.SCREENSHOT) else stringResource(shortcuts.first().label)
            PadKey(stringResource(R.string.vi_shot), bar, description = description) {
                mods = VirtualModifiers()
                if (nativeShot) session.system(SystemAction.SCREENSHOT)
                else session.input(Input.chord(shortcuts.first().codes))
            }
        }
    }
    if (activePage == shortcutPage) {
        Column(Modifier.heightIn(max = (height + 4.dp) * 6).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(4.dp)) {
            if (shortcuts.isEmpty()) {
                actions.chunked(2).forEach { pair ->
                    KeyRow(Modifier.height(IntrinsicSize.Min)) {
                        pair.forEach { action -> ShortcutKey(actionLabel(action)) { session.system(action) } }
                    }
                }
            } else {
                shortcuts.chunked(2).forEach { pair ->
                    KeyRow(Modifier.height(IntrinsicSize.Min)) {
                        pair.forEach { combo ->
                            ShortcutKey(stringResource(combo.label), combo.keys(os)) {
                                session.input(Input.chord(combo.codes))
                            }
                        }
                    }
                }
            }
        }
        return
    }
    val shift = mods.selected.any { it.startsWith("Shift") }
    val renderKey: @Composable RowScope.(String) -> Unit = { code ->
        val modifier = code in VirtualKeys.modifiers || code in listOf("ShiftRight", "ControlRight", "AltRight", "MetaRight")
        val label = VirtualKeys.label(code, shift, os == OsKind.MAC) + if (code in mods.locked) " •" else ""
        val ratio = when (code) {
            "Space" -> 2.3f
            "ShiftLeft", "Backspace", "CapsLock" -> 1.4f
            else -> 1f
        }
        PadKey(label, height, ratio, code in mods.selected, code) {
            if (modifier) mods = mods.toggle(code)
            else {
                session.input(Input.chord(mods.selected + code))
                mods = mods.afterStroke()
            }
        }
    }
    KeyRow {
        VirtualKeys.modifiers.forEach { renderKey(it) }
        if (mods.selected.isEmpty()) {
            Text(
                stringResource(R.string.vi_mod_hint),
                Modifier.weight(2.6f).height(height).fitKeyLabel(),
                fontSize = 10.sp, lineHeight = 11.sp, textAlign = TextAlign.Center,
                color = MaterialTheme.colorScheme.onSurfaceVariant, softWrap = false,
            )
        } else {
            PadKey(stringResource(R.string.vi_send), height, ratio = 1.3f) {
                session.input(Input.chord(mods.selected))
                mods = VirtualModifiers()
            }
            PadKey(stringResource(R.string.vi_clear), height, ratio = 1.3f) { mods = VirtualModifiers() }
        }
    }
    VirtualKeys.rows[activePage].forEach { row ->
        KeyRow { row.forEach { renderKey(it) } }
    }
}

/** The remote image remains the trackpad while this mouse-shaped controller floats above it. */
internal class VirtualMouseLayout(
    val margin: Float,
    val gap: Float,
    val trailingWidth: Float,
    val trailingHeight: Float,
    val onPosition: (Float, Float) -> Unit,
)

/** Fit keeps its natural center. Zoom keeps the current pan until the pointer reaches a safe edge. */
internal fun mouseViewportOrigin(
    origin: Float, length: Float, pointer: Float, viewport: Float, margin: Float, trailing: Float,
): Float {
    val natural = if (length <= viewport) (viewport - length) / 2f else origin.coerceIn(viewport - length, 0f)
    return (natural + pointer).coerceIn(margin, maxOf(margin, viewport - trailing)) - pointer
}

@Composable
internal fun FloatingVirtualMouse(
    session: RemoteSession,
    view: RemoteView,
    speed: Int,
    onSpeed: (Int) -> Unit,
    collapsed: Boolean,
    onCollapse: (Boolean) -> Unit,
    collapsedPosition: IntOffset?,
    onMoveCollapsed: (IntOffset) -> Unit,
    modifier: Modifier = Modifier,
) {
    val density = LocalDensity.current
    var position by remember(session) { mutableStateOf(IntOffset.Zero) }
    var dragLocked by remember(session) { mutableStateOf(false) }
    var optionsOpen by remember(session, collapsed) { mutableStateOf(false) }
    BoxWithConstraints(modifier) {
        val bounds = IntSize(constraints.maxWidth, constraints.maxHeight)
        if (collapsed) {
            val diameter = with(density) { 44.dp.roundToPx() }
            val widget = IntSize(diameter, diameter)
            val margin = with(density) { 6.dp.roundToPx() }
            val anchor = clampMousePosition(collapsedPosition ?: position, bounds, widget, margin)
            LaunchedEffect(bounds, widget) { if (collapsedPosition == null) onMoveCollapsed(anchor) }
            CollapsedMouse(anchor, bounds, widget, margin, onMoveCollapsed) { onCollapse(false) }
            return@BoxWithConstraints
        }
        val margin = 6.dp
        val side = 34.dp
        val maxBodyWidth = minOf(
            (maxWidth * .32f).coerceAtLeast(110.dp),
            ((maxWidth - margin * 2f - side) / 1.23f).coerceAtLeast(1.dp),
        )
        val bodyHeight = minOf((maxHeight * .33f).coerceIn(120.dp, 180.dp), maxBodyWidth / .91f,
            (maxHeight - margin * 2f).coerceAtLeast(1.dp))
        val bodyWidth = bodyHeight * .91f
        val gap = bodyWidth * .23f
        val widgetWidth = bodyWidth + side
        fun button(name: String, down: Boolean) {
            if (down) session.mouseMove(view.gestures.cursorX, view.gestures.cursorY)
            session.mouseButton(name, down)
        }
        fun click(name: String) {
            if (name == "left" && dragLocked) return
            session.input(listOf(Input.move(view.gestures.cursorX, view.gestures.cursorY),
                Input.button(name, true), Input.button(name, false)))
        }
        DisposableEffect(view, session, bodyWidth, bodyHeight, density) {
            with(density) {
                view.setVirtualMouse(VirtualMouseLayout(
                    margin.toPx(), gap.toPx(), (gap + widgetWidth + margin).toPx(), (bodyHeight + margin).toPx(),
                ) { x, y -> position = IntOffset(x.roundToInt(), y.roundToInt()) })
            }
            onDispose {
                if (dragLocked) {
                    button("left", false)
                    dragLocked = false
                }
                view.setVirtualMouse(null)
            }
        }
        Row(Modifier.offset { position }.width(widgetWidth)) {
            MouseBody(session, view, speed, dragLocked, bodyHeight, bodyWidth, ::button, ::click)
            Column(Modifier.width(side), horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(3.dp)) {
                MouseTool(Icons.Outlined.Close, R.string.vi_mouse_close) { onCollapse(true) }
                MouseTool(Icons.Outlined.Tune, R.string.vi_options) { optionsOpen = !optionsOpen }
                if (dragLocked) {
                    MouseTool(Icons.Outlined.Lock, R.string.vi_release) {
                        button("left", false)
                        dragLocked = false
                    }
                }
            }
        }
        if (optionsOpen) {
            val optionsWidth = minOf(maxWidth, 226.dp)
            var optionSize by remember { mutableStateOf(IntSize.Zero) }
            Surface(
                modifier = Modifier.offset {
                    val below = position.y + with(density) { bodyHeight.roundToPx() }
                    val y = if (below + optionSize.height <= bounds.height) below else position.y - optionSize.height
                    clampMousePosition(IntOffset(position.x, y), bounds, optionSize)
                }.width(optionsWidth).onSizeChanged { optionSize = it },
                shape = RoundedCornerShape(14.dp),
                shadowElevation = 4.dp,
            ) {
                Column(Modifier.verticalScroll(rememberScrollState()).padding(8.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                    KeyRow {
                        PadKey(stringResource(if (dragLocked) R.string.vi_release else R.string.vi_drag),
                            32.dp, active = dragLocked, ratio = 1.3f) {
                            dragLocked = !dragLocked
                            button("left", dragLocked)
                            optionsOpen = false
                        }
                        PadKey(stringResource(R.string.vi_back), 32.dp) { click("back") }
                        PadKey(stringResource(R.string.vi_forward), 32.dp) { click("forward") }
                    }
                    KeyRow {
                        PadKey("−", 30.dp, description = stringResource(R.string.vi_slower)) {
                            onSpeed((speed - Settings.TRACKPAD_SENS_STEP).coerceAtLeast(Settings.TRACKPAD_SENS_MIN))
                        }
                        PadKey("$speed%", 30.dp, ratio = 1.25f, description = stringResource(R.string.vi_reset_speed)) {
                            onSpeed(100)
                        }
                        PadKey("+", 30.dp, description = stringResource(R.string.vi_faster)) {
                            onSpeed((speed + Settings.TRACKPAD_SENS_STEP).coerceAtMost(Settings.TRACKPAD_SENS_MAX))
                        }
                    }
                    Text(stringResource(R.string.vi_mouse_move_hint), style = MaterialTheme.typography.labelSmall)
                }
            }
        }
    }
}

@Composable
private fun MouseTool(icon: ImageVector, description: Int, action: () -> Unit) {
    Box(Modifier.size(32.dp).clip(CircleShape).background(Color(0x94293750))
        .clickable(role = Role.Button, onClick = action), contentAlignment = Alignment.Center) {
        Icon(icon, stringResource(description), tint = Color.White, modifier = Modifier.size(18.dp))
    }
}

private val mouseShell = Color(0xFFE3EEFF)
private val mouseOutline = Color(0xFF617999)
private val mousePressed = Color(0xFF8BB6FC)
private val mouseInk = Color(0xFF314968)

@Composable
private fun CollapsedMouse(
    anchor: IntOffset,
    bounds: IntSize,
    size: IntSize,
    margin: Int,
    onMove: (IntOffset) -> Unit,
    onExpand: () -> Unit,
) {
    val currentAnchor by rememberUpdatedState(anchor)
    val move by rememberUpdatedState(onMove)
    val density = LocalDensity.current
    val slop = with(density) { 8.dp.toPx() }
    Surface(
        modifier = Modifier
            .offset { anchor }
            .size(44.dp)
            .pointerInput(bounds, size, margin, slop) {
                // One recognizer owns both actions. A child clickable used to
                // consume ACTION_DOWN before the outer drag detector saw it,
                // so dragging the collapsed mouse could turn into a tap.
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    down.consume()
                    val origin = currentAnchor
                    var last = down.position
                    var travel = Offset.Zero
                    var dragging = false
                    while (true) {
                        val change = awaitPointerEvent().changes
                            .firstOrNull { it.id == down.id } ?: break
                        val delta = change.position - last
                        if (delta != Offset.Zero) {
                            travel += delta
                            last = change.position
                        }
                        if (!dragging && travel.getDistance() >= slop) dragging = true
                        if (dragging) {
                            change.consume()
                            val next = origin + IntOffset(travel.x.roundToInt(), travel.y.roundToInt())
                            move(clampMousePosition(next, bounds, size, margin))
                        }
                        if (!change.pressed) {
                            if (!dragging) onExpand()
                            break
                        }
                    }
                }
            },
        shape = CircleShape,
        color = Color(0xDCE3EEFF),
        border = BorderStroke(1.dp, mouseOutline.copy(alpha = .35f)),
        shadowElevation = 3.dp,
    ) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Icon(Icons.Outlined.Mouse, stringResource(R.string.vi_mouse_expand),
                tint = mouseInk, modifier = Modifier.size(23.dp))
        }
    }
}

@Composable
private fun MouseBody(
    session: RemoteSession,
    view: RemoteView,
    speed: Int,
    locked: Boolean,
    height: Dp,
    width: Dp,
    button: (String, Boolean) -> Unit,
    click: (String) -> Unit,
) {
    val shape = RoundedCornerShape(33, 33, 24, 24)
    val grip = remember(view, speed) { MouseGrip(speed, view::moveVirtualMouse) }
    var wheel by remember { mutableStateOf<Offset?>(null) }
    val split = height * .58f
    val centerWidth = (width * .26f).coerceIn(30.dp, 40.dp)
    val centerShape = RoundedCornerShape(9.dp)
    Box(Modifier.width(width).height(height)) {
        Box(Modifier.fillMaxSize().graphicsLayer { alpha = if (wheel == null) .74f else 0f }
            .clip(shape).background(mouseShell).border(1.dp, mouseOutline, shape)) {
            Row(Modifier.fillMaxWidth().height(split)) {
                MousePressArea("left", R.string.vi_left, locked, button, click, view, speed,
                    Modifier.weight(1f).fillMaxHeight())
                Box(Modifier.fillMaxHeight().width(1.dp).background(mouseOutline))
                MousePressArea("right", R.string.vi_right, false, button, click, view, speed,
                    Modifier.weight(1f).fillMaxHeight())
            }
            MouseTravelArea(grip, Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(height - split))
            Box(Modifier.offset(y = split).fillMaxWidth().height(1.dp).background(mouseOutline))
            MousePressArea("middle", R.string.vi_middle, false, button, click, view, speed,
                Modifier.align(Alignment.TopCenter).offset(y = split - centerWidth / 2f)
                    .size(centerWidth).clip(centerShape).border(1.dp, mouseOutline, centerShape))
            MouseWheelArea(session, { wheel = it },
                Modifier.align(Alignment.TopCenter).offset(y = height * .07f)
                    .width(centerWidth).height(height * .31f)
                    .clip(centerShape).background(Color(0xFFF4F8FF)).border(1.dp, mouseOutline, centerShape))
        }
        wheel?.let { WheelCross(it, Modifier.fillMaxSize()) }
    }
}

internal fun clampMousePosition(position: IntOffset, container: IntSize, widget: IntSize, margin: Int = 0): IntOffset {
    fun clamp(value: Int, room: Int): Int {
        val available = room.coerceAtLeast(0)
        val inset = minOf(margin, available / 2)
        return value.coerceIn(inset, available - inset)
    }
    return IntOffset(clamp(position.x, container.width - widget.width), clamp(position.y, container.height - widget.height))
}

@Composable
private fun MousePressArea(
    name: String,
    label: Int,
    locked: Boolean,
    button: (String, Boolean) -> Unit,
    click: (String) -> Unit,
    view: RemoteView,
    speed: Int,
    modifier: Modifier,
) {
    var pressed by remember { mutableStateOf(false) }
    var coordinates by remember { mutableStateOf<LayoutCoordinates?>(null) }
    val description = stringResource(label)
    val middle = name == "middle"
    val normal = if (middle) Color(0xFFF4F8FF) else Color.Transparent
    Box(
        modifier.background(if (locked || pressed) mousePressed else normal)
            .onGloballyPositioned { coordinates = it }
            .semantics {
                role = Role.Button
                contentDescription = description
                selected = locked || pressed
                onClick {
                    if (!locked) click(name)
                    !locked
                }
            }
            .pointerInput(view, name, locked, speed) {
                awaitEachGesture {
                    val down = awaitFirstDown()
                    val layout = coordinates ?: return@awaitEachGesture
                    val start = layout.localToRoot(down.position)
                    var last = start
                    down.consume()
                    pressed = true
                    if (!locked) button(name, true)
                    try {
                        while (true) {
                            val point = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                            if (!layout.isAttached || point.isConsumed) break
                            val current = layout.localToRoot(point.position)
                            // 一旦开始拖动，逐帧保留小于一个像素的移动。
                            if (last != start || (current - start).getDistance() >= 2.dp.toPx()) {
                                val delta = (current - last) * (speed / 100f)
                                if (delta != Offset.Zero) view.moveVirtualMouse(delta.x, delta.y)
                                last = current
                            }
                            point.consume()
                            if (!point.pressed) break
                        }
                    } finally {
                        pressed = false
                        if (!locked) button(name, false)
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        if (middle) Text("＝", color = mouseInk, fontSize = 18.sp, fontWeight = FontWeight.Bold)
    }
}

@Composable
private fun MouseTravelArea(grip: MouseGrip, modifier: Modifier) {
    val trackpadDescription = stringResource(R.string.vi_mouse_drag_handle)
    var padCoordinates by remember { mutableStateOf<LayoutCoordinates?>(null) }
    var touched by remember(grip) { mutableStateOf(false) }
    Box(
        modifier.background(if (touched) mousePressed else Color.Transparent)
            .onGloballyPositioned { padCoordinates = it }
            .semantics { contentDescription = trackpadDescription }
            .pointerInput(grip) {
                awaitEachGesture {
                    val first = awaitFirstDown()
                    // The widget moves during a gesture. Track the finger in root coordinates
                    // so its own movement never subtracts from the next pointer delta.
                    val coordinates = padCoordinates ?: return@awaitEachGesture
                    val start = coordinates.localToRoot(first.position)
                    touched = true
                    grip.down(start.x, start.y)
                    first.consume()
                    try {
                        while (true) {
                            val event = awaitPointerEvent()
                            val finger = event.changes.firstOrNull { it.id == first.id } ?: break
                            if (!coordinates.isAttached || finger.isConsumed) break
                            val point = coordinates.localToRoot(finger.position)
                            grip.move(point.x, point.y)
                            finger.consume()
                            if (!finger.pressed) break
                        }
                    } finally {
                        touched = false
                    }
                }
            },
    )
}

internal fun wheelStep(offset: Offset, deadZone: Float): IntOffset {
    val x = offset.x
    val y = offset.y
    return when {
        maxOf(kotlin.math.abs(x), kotlin.math.abs(y)) < deadZone -> IntOffset.Zero
        kotlin.math.abs(x) > kotlin.math.abs(y) -> IntOffset(if (x > 0f) 120 else -120, 0)
        else -> IntOffset(0, if (y > 0f) -120 else 120)
    }
}

@Composable
private fun MouseWheelArea(session: RemoteSession, setWheel: (Offset?) -> Unit, modifier: Modifier) {
    val scope = rememberCoroutineScope()
    val label = stringResource(R.string.vi_wheel)
    val up = stringResource(R.string.vi_scroll_up)
    val down = stringResource(R.string.vi_scroll_down)
    Box(
        modifier.semantics {
            contentDescription = label
            customActions = listOf(
                CustomAccessibilityAction(up) { session.wheel(0, 120); true },
                CustomAccessibilityAction(down) { session.wheel(0, -120); true },
            )
        }.pointerInput(session) {
            awaitEachGesture {
                val first = awaitFirstDown()
                val deadZone = 7.dp.toPx()
                first.consume()
                setWheel(Offset.Zero)
                var moved = false
                var direction = IntOffset.Zero
                var repeating: Job? = null
                try {
                    while (true) {
                        val point = awaitPointerEvent().changes.firstOrNull { it.id == first.id } ?: break
                        if (point.isConsumed) break
                        val delta = point.position - first.position
                        val step = wheelStep(delta, deadZone)
                        point.consume()
                        if (!point.pressed) {
                            if (!moved && step != IntOffset.Zero) {
                                session.wheel(step.x, step.y)
                            } else if (!moved && point.uptimeMillis - first.uptimeMillis <= 300L) {
                                session.wheel(0, if (first.position.y < size.height / 2f) 120 else -120)
                            }
                            break
                        }
                        setWheel(delta)
                        if (step == direction) continue
                        direction = step
                        repeating?.cancel()
                        if (step == IntOffset.Zero) continue
                        // A quick flick can start and end between two rendered frames.
                        moved = true
                        session.wheel(step.x, step.y)
                        repeating = scope.launch {
                            while (true) {
                                delay(110)
                                session.wheel(step.x, step.y)
                            }
                        }
                    }
                } finally {
                    repeating?.cancel()
                    setWheel(null)
                }
            }
        },
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Icon(Icons.Outlined.KeyboardArrowDown, null, Modifier.size(15.dp).graphicsLayer { rotationZ = 180f }, tint = mouseInk)
            Icon(Icons.Outlined.KeyboardArrowDown, null, Modifier.size(15.dp), tint = mouseInk)
        }
    }
}

@Composable
private fun WheelCross(delta: Offset, modifier: Modifier) {
    val density = LocalDensity.current
    val step = wheelStep(delta, with(density) { 7.dp.toPx() })
    val color = Color(0xFF415777)
    BoxWithConstraints(modifier, contentAlignment = Alignment.Center) {
        val arm = maxWidth * .32f
        val thumb = maxWidth * .22f
        val arrow = Modifier.padding(maxWidth * .02f).size(maxWidth * .16f)
        // Apply opacity to the whole track so its center is as light as the arms.
        Box(Modifier.fillMaxSize().graphicsLayer { alpha = .58f }, contentAlignment = Alignment.Center) {
            Box(Modifier.fillMaxWidth().height(arm).background(color, CircleShape))
            Box(Modifier.width(arm).fillMaxHeight().background(color, CircleShape))
        }
        val chevron = Icons.Outlined.KeyboardArrowDown
        Icon(chevron, null, arrow.align(Alignment.TopCenter).graphicsLayer { rotationZ = 180f }, tint = Color.White)
        Icon(chevron, null, arrow.align(Alignment.BottomCenter), tint = Color.White)
        Icon(chevron, null, arrow.align(Alignment.CenterStart).graphicsLayer { rotationZ = 90f }, tint = Color.White)
        Icon(chevron, null, arrow.align(Alignment.CenterEnd).graphicsLayer { rotationZ = -90f }, tint = Color.White)
        Box(Modifier.offset {
            val limit = thumb.toPx() * .85f
            val x = if (step.x == 0) 0f else delta.x.coerceIn(-limit, limit)
            val y = if (step.y == 0) 0f else delta.y.coerceIn(-limit, limit)
            IntOffset(x.roundToInt(), y.roundToInt())
        }.size(thumb).background(Color(0xFF70A9FF), CircleShape).border(2.dp, Color.White, CircleShape))
    }
}

/** The grip has no click or scroll output. Only the first contact drives it. */
internal class MouseGrip(sensitivityPercent: Int, private val onMove: (Float, Float) -> Unit) {
    private val sensitivity = sensitivityPercent / 100f
    private var x = 0f
    private var y = 0f
    private var moved = false

    fun down(startX: Float, startY: Float) {
        x = startX
        y = startY
        moved = false
    }

    fun move(nextX: Float, nextY: Float) {
        val dx = nextX - x
        val dy = nextY - y
        if (!moved && hypot(dx, dy) < 1.5f) return
        moved = true
        x = nextX
        y = nextY
        if (dx != 0f || dy != 0f) onMove(dx * sensitivity, dy * sensitivity)
    }
}
