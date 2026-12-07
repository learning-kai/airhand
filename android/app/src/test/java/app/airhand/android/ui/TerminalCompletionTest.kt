package app.airhand.android.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TerminalCompletionTest {
    @Test
    fun gitSubcommandsAndCursorPlacement() {
        val list = computeTerminalSuggestions(
            input = "git co",
            isWindows = true,
            history = emptyList(),
            pathQuery = null,
            remoteEntries = emptyList(),
        )
        val commit = list.firstOrNull { it.insertText == "git commit -m \"\"" }
        assertNotNull(commit)
        assertEquals(commit!!.insertText.length - 1, commit.cursorPos)
        assertEquals(TermSuggestKind.SUBCMD, commit.kind)
    }

    @Test
    fun historyAndRemoteDirectoryCompletionPrioritized() {
        val q = extractRemotePathQuery("cd Pro", "C:\\Users\\demo", isWindows = true)
        assertNotNull(q)
        assertEquals("C:\\Users\\demo", q!!.dirPath)
        assertEquals("Pro", q.prefix)
        assertTrue(q.dirsOnly)

        val entries = listOf(
            RemoteDirEntry("Projects", isDir = true),
            RemoteDirEntry("Program Files", isDir = true),
            RemoteDirEntry("profile.txt", isDir = false),
        )
        val suggestions = computeTerminalSuggestions(
            input = "cd Pro",
            isWindows = true,
            history = listOf("cd Projects\\airhand"),
            pathQuery = q,
            remoteEntries = entries,
        )
        assertEquals("cd Projects\\airhand", suggestions[0].insertText)
        assertEquals(TermSuggestKind.HISTORY, suggestions[0].kind)
        // Directories only for `cd`, and spaces automatically quoted
        assertTrue(suggestions.any { it.insertText == "cd Projects\\" && it.kind == TermSuggestKind.DIR })
        assertTrue(suggestions.any { it.insertText == "cd \"Program Files\\\"" && it.kind == TermSuggestKind.DIR })
        assertTrue(suggestions.none { it.label.contains("profile.txt") })
    }

    @Test
    fun predictCwdTracksRelativeAndParentCd() {
        assertEquals("C:\\Users\\demo\\airhand", predictCwdAfterCommand("C:\\Users\\demo", "cd airhand", true))
        assertEquals("C:\\Users", predictCwdAfterCommand("C:\\Users\\demo", "cd ..", true))
        assertEquals("D:\\work", predictCwdAfterCommand("C:\\Users\\demo", "cd D:\\work", true))
        assertEquals("/home/user/app", predictCwdAfterCommand("/home/user", "cd app", false))
        assertEquals("/home", predictCwdAfterCommand("/home/user", "cd ..", false))
    }

    @Test
    fun ansiColorParsingPreservesTextAndStripsOsc() {
        val (clean, cleared) = normalizeTerminalChunk("\u001B]0;PowerShell\u0007\u001B[32mOK\u001B[0m\r\n")
        assertEquals(false, cleared)
        val parsed = parseAnsiToAnnotatedString(clean)
        assertEquals("OK\n", parsed.text)
        assertTrue(parsed.spanStyles.isNotEmpty())
    }
}
