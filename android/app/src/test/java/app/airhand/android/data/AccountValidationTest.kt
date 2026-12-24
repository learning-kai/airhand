package app.airhand.android.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AccountValidationTest {
    @Test
    fun acceptsAnEmptyRepositoryAndQuotedRevisionTagsOnly() {
        val hash = "ab".repeat(32)
        assertEquals("\"missing\"", AccountValidation.repoRevision("\"missing\""))
        assertEquals("\"$hash\"", AccountValidation.repoRevision("\"$hash\""))
        listOf(null, "missing", hash, "\"123\"", "\"$hash\"\r\n").forEach {
            assertNull(AccountValidation.repoRevision(it))
        }
    }

    @Test
    fun verifiesIdentityAndAccountFlagsWithStrictTypes() {
        val me = JSONObject().put("id", "alice").put("disabled", false)
        assertEquals("alice", AccountValidation.identity(me, "alice"))
        assertNull(AccountValidation.identity(me, "bob"))
        assertNull(AccountValidation.identity(me.put("disabled", true)))
        assertNull(AccountValidation.identity(me.put("disabled", "false")))
        assertNull(AccountValidation.identity(me.put("disabled", false).put("ok", false)))
        assertNull(AccountValidation.identity(JSONObject().put("id", 123)))
        assertNull(AccountValidation.identity(JSONObject().put("id", "  ")))
        assertNull(AccountValidation.token("a\r\nb"))
        assertNull(AccountValidation.token(JSONObject.NULL))
    }

    @Test
    fun boundsLifetimeAndOfflineGrace() {
        assertEquals(60100L, AccountValidation.expiresAt(60, 100))
        listOf(-2, 0, "50", 1.5, Long.MAX_VALUE).forEach { assertNull(AccountValidation.expiresAt(it, 100)) }
        assertTrue(AccountValidation.recent(2, 100, 99))
        assertFalse(AccountValidation.recent(2, 100, 100))
        assertFalse(AccountValidation.recent(101, 200, 100))
        assertFalse(AccountValidation.recent(1, Long.MAX_VALUE, 8L * 86400000))
    }
}
