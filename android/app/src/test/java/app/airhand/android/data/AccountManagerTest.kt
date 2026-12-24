package app.airhand.android.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AccountManagerTest {
    @Test
    fun passwordComplexityRuleMatchesBackend() {
        assertTrue(AccountManager.validatePassword("Abcd1234!"))
        assertTrue(AccountManager.validatePassword("P@ssw0rd2026"))
        assertFalse(AccountManager.validatePassword("Ab1!")) // too short
        assertFalse(AccountManager.validatePassword("Ab1!" + "a".repeat(20))) // too long
        assertFalse(AccountManager.validatePassword("abcd1234!")) // missing uppercase
        assertFalse(AccountManager.validatePassword("ABCD1234!")) // missing lowercase
        assertFalse(AccountManager.validatePassword("Abcdefgh!")) // missing digit
        assertFalse(AccountManager.validatePassword("Abcd12345")) // missing special char
    }

    @Test
    fun masksChineseMobilePhonesCleanly() {
        assertEquals("+86 138****8000", AccountManager.maskPhone("+8613800138000"))
        assertEquals("13800138000", AccountManager.maskPhone("13800138000"))
    }

    @Test
    fun mapsBackendErrorCodes() {
        assertEquals("AUTH:not_allowed", AccountManager.mapApiError(403, JSONObject().put("error", "not_allowed")))
        assertEquals("AUTH:cooldown:45", AccountManager.mapApiError(429, JSONObject().put("error", "cooldown").put("retry_after", 45)))
        assertEquals("AUTH:invalid_current_password", AccountManager.mapApiError(401, JSONObject().put("error", "invalid_current_password")))
        assertEquals("AUTH:qr_expired", AccountManager.mapApiError(404, JSONObject().put("error", "qr_not_found")))
        assertEquals("AUTH:captcha_required", AccountManager.mapApiError(400, JSONObject().put("error", "captcha_required")))
        assertEquals("AUTH:captcha_failed", AccountManager.mapApiError(400, JSONObject().put("error", "captcha_failed")))
        assertEquals("AUTH:captcha_expired", AccountManager.mapApiError(400, JSONObject().put("error", "captcha_invalid")))
        assertEquals("AUTH:http_502", AccountManager.mapApiError(502, JSONObject()))
    }

    @Test
    fun classifiesTransientGlitchesAsOfflineGraceAndExplicitRejectionsAsRevoke() {
        // 真实鉴权拒绝必须立刻吊销
        assertEquals(
            AccountManager.VerifyDecision.REVOKE to "AUTH:unauthorized",
            AccountManager.classifyVerifyFailure(401, JSONObject().put("error", "unauthorized"), true, "u1", true),
        )
        assertEquals(
            AccountManager.VerifyDecision.REVOKE to "AUTH:not_allowed",
            AccountManager.classifyVerifyFailure(403, JSONObject().put("error", "not_allowed"), true, "u1", true),
        )
        assertEquals(
            AccountManager.VerifyDecision.REVOKE to "AUTH:user_disabled",
            AccountManager.classifyVerifyFailure(200, JSONObject().put("disabled", true), true, "u1", true),
        )
        assertEquals(
            AccountManager.VerifyDecision.REVOKE to "AUTH:account_changed",
            AccountManager.classifyVerifyFailure(200, JSONObject().put("id", "u2"), true, "u1", true),
        )

        // 非 JSON 200（断流/门户 HTML）、302 跳转、非 JSON 403 WAF、5xx 在宽限期内绝不能误踢
        assertEquals(
            AccountManager.VerifyDecision.OFFLINE_GRACE to null,
            AccountManager.classifyVerifyFailure(200, JSONObject(), false, "u1", true),
        )
        assertEquals(
            AccountManager.VerifyDecision.OFFLINE_GRACE to null,
            AccountManager.classifyVerifyFailure(302, JSONObject(), false, "u1", true),
        )
        assertEquals(
            AccountManager.VerifyDecision.OFFLINE_GRACE to null,
            AccountManager.classifyVerifyFailure(403, JSONObject(), false, "u1", true),
        )
        assertEquals(
            AccountManager.VerifyDecision.OFFLINE_GRACE to null,
            AccountManager.classifyVerifyFailure(null, JSONObject(), false, "u1", true),
        )

        // 超过离线宽限期后才触发重新登录
        assertEquals(
            AccountManager.VerifyDecision.REVOKE to "AUTH:invalid_response",
            AccountManager.classifyVerifyFailure(200, JSONObject(), false, "u1", false),
        )
        assertEquals(
            AccountManager.VerifyDecision.REVOKE to "AUTH:network_error",
            AccountManager.classifyVerifyFailure(302, JSONObject(), false, "u1", false),
        )
    }
}
