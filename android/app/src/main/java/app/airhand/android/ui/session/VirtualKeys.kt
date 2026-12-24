package app.airhand.android.ui.session

/** Physical key codes are sent unchanged. Labels reflect a US layout and the remote OS. */
internal object VirtualKeys {
    val modifiers = listOf("ControlLeft", "AltLeft", "ShiftLeft", "MetaLeft")
    val rows = listOf(
        listOf(
            "1234567890".map { "Digit$it" },
            "QWERTYUIOP".map { "Key$it" },
            "ASDFGHJKL".map { "Key$it" } + "Enter",
            listOf("ShiftLeft") + "ZXCVBNM".map { "Key$it" } + "Backspace",
            listOf("Escape", "Tab", "CapsLock", "Space", "Comma", "Period", "ArrowLeft", "ArrowRight"),
        ),
        listOf(
            listOf("Backquote", "Minus", "Equal", "BracketLeft", "BracketRight", "Backslash"),
            listOf("Semicolon", "Quote", "Comma", "Period", "Slash", "IntlBackslash"),
            listOf("ShiftRight", "ControlRight", "AltRight", "MetaRight", "ContextMenu"),
            listOf("Tab", "Space", "Enter", "Backspace"),
        ),
        listOf(
            (1..6).map { "F$it" },
            (7..12).map { "F$it" },
            listOf("Escape", "PrintScreen", "ScrollLock", "Pause", "Insert", "Delete"),
            listOf("Home", "PageUp", "ArrowUp", "PageDown", "End"),
            listOf("Tab", "ArrowLeft", "ArrowDown", "ArrowRight", "Enter"),
        ),
        listOf(
            listOf("NumLock", "NumpadDivide", "NumpadMultiply", "NumpadSubtract"),
            listOf("Numpad7", "Numpad8", "Numpad9", "NumpadAdd"),
            listOf("Numpad4", "Numpad5", "Numpad6", "NumpadEqual"),
            listOf("Numpad1", "Numpad2", "Numpad3", "Backspace"),
            listOf("Numpad0", "NumpadDecimal", "NumpadComma", "NumpadEnter"),
        ),
    )
    private val labels = mapOf(
        "Escape" to "Esc", "CapsLock" to "Caps", "Backspace" to "⌫", "Enter" to "↵", "Space" to "Space",
        "ControlLeft" to "Ctrl", "AltLeft" to "Alt", "ShiftLeft" to "Shift", "MetaLeft" to "Win",
        "ControlRight" to "R Ctrl", "AltRight" to "R Alt", "ShiftRight" to "R Shift", "MetaRight" to "R Win",
        "ArrowLeft" to "←", "ArrowRight" to "→", "ArrowUp" to "↑", "ArrowDown" to "↓",
        "ContextMenu" to "Menu", "PrintScreen" to "PrtSc", "ScrollLock" to "ScrLk",
        "Insert" to "Ins", "Delete" to "Del", "PageUp" to "PgUp", "PageDown" to "PgDn",
        "NumpadEnter" to "↵", "NumpadDecimal" to ".", "NumpadComma" to ",", "NumpadDivide" to "÷",
        "NumpadMultiply" to "×", "NumpadAdd" to "+", "NumpadSubtract" to "−", "NumpadEqual" to "=",
    )
    private val symbols = mapOf(
        "Backquote" to "\u0060~", "Minus" to "-_", "Equal" to "=+", "BracketLeft" to "[{", "BracketRight" to "]}",
        "Backslash" to "\\|", "Semicolon" to ";:", "Quote" to "'\"", "Comma" to ",<", "Period" to ".>",
        "Slash" to "/?", "IntlBackslash" to "\\|",
    )
    fun label(code: String, shift: Boolean, mac: Boolean): String {
        if (mac && code.startsWith("Meta")) return if (code == "MetaLeft") "⌘" else "R ⌘"
        if (mac && code.startsWith("Alt")) return if (code == "AltLeft") "⌥" else "R ⌥"
        if (shift && code.startsWith("Digit")) return ")!@#\$%^&*("[code.last().digitToInt()].toString()
        symbols[code]?.let { return it[if (shift) 1 else 0].toString() }
        return labels[code] ?: code.removePrefix("Key").removePrefix("Digit").removePrefix("Numpad")
    }
}

/** Modifiers stay local until a key is tapped, so a lost connection cannot leave them held. */
internal data class VirtualModifiers(val selected: List<String> = emptyList(), val locked: Set<String> = emptySet()) {
    fun toggle(code: String): VirtualModifiers = when (code) {
        in locked -> copy(selected = selected - code, locked = locked - code)
        in selected -> copy(locked = locked + code)
        else -> copy(selected = selected + code)
    }
    fun afterStroke() = copy(selected = selected.filter { it in locked })
}
