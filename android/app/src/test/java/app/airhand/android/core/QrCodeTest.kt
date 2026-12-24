package app.airhand.android.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class QrCodeTest {
    private val sampleFp = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

    @Test
    fun qrMatrixHasValidFinderAndSize() {
        val uri = QrInvite.formatDevice("123456", "654321", "My PC", "relay.example.com:4433", sampleFp)
        val m = QrCode.encodeMatrix(uri)
        assertTrue("QR matrix should be non-empty", m.isNotEmpty())
        val n = m.size
        assertTrue("QR size should satisfy 4*v+17", (n - 17) % 4 == 0)
        assertEquals(n, m[0].size)
        // Top-left 7x7 finder outer border must be dark
        for (i in 0..6) {
            assertTrue(m[0][i])
            assertTrue(m[6][i])
            assertTrue(m[i][0])
            assertTrue(m[i][6])
        }
    }

    @Test
    fun roundTripsAllFourInviteTypes() {
        val srvUri = QrInvite.formatServer("relay.example.com:4433", sampleFp, "Home")
        assertEquals(
            AirhandInvite.Server("relay.example.com:4433", sampleFp, "Home"),
            QrInvite.parse(srvUri),
        )

        val devUri = QrInvite.formatDevice("234567", "891011", "Work PC", "relay.example.com:4433", sampleFp)
        assertEquals(
            AirhandInvite.Device("234567", "891011", "Work PC", "relay.example.com:4433", sampleFp),
            QrInvite.parse(devUri),
        )

        val davUri = QrInvite.formatWebDav("https://dav.example.com/airhand/", "alice", "p@ss&1", "sync.json")
        assertEquals(
            AirhandInvite.WebDav("https://dav.example.com/airhand/", "alice", "p@ss&1", "sync.json"),
            QrInvite.parse(davUri),
        )

        val dropUri = QrInvite.formatScanDropServer("https://drop.example.com/")
        assertEquals(
            AirhandInvite.ScanDropServer("https://drop.example.com/"),
            QrInvite.parse(dropUri),
        )

        val room = QrInvite.parse("https://drop.example.com/?room=abcd1234#k=secret")
        assertNotNull(room)
        assertEquals(
            AirhandInvite.ScanDropRoom(
                url = "https://drop.example.com/?room=abcd1234#k=secret",
                roomId = "abcd1234",
                baseUrl = "https://drop.example.com/",
                keyB64 = "secret",
            ),
            room,
        )

        val accountRoom = QrInvite.parse(
            "https://drop.example.com/?room=0123456789abcdef0123456789abcdef&account=1#k=secret",
        )
        assertEquals(true, (accountRoom as AirhandInvite.ScanDropRoom).accountRoom)

        val sdKey = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef0123456789_"
        val unifiedUri = QrInvite.formatDevice(
            code = "234567",
            pairing = "891011",
            name = "Work PC",
            sdRoom = "ab12cd34",
            sdKey = sdKey,
        )
        assertEquals(
            AirhandInvite.Device(
                code = "234567",
                pairing = "891011",
                name = "Work PC",
                sdRoom = "ab12cd34",
                sdKey = sdKey,
            ),
            QrInvite.parse(unifiedUri),
        )

        val authInv = QrInvite.parse("airhand://auth?id=qr_AbCdEf1234567890_xyz")
        assertEquals(AirhandInvite.AuthQr("qr_AbCdEf1234567890_xyz"), authInv)
        assertEquals(null, QrInvite.parse("airhand://auth?id=short"))
    }

    @Test
    fun scandropCryptoAndChunkFrameRoundTrip() {
        val key = ScanDropCrypto.randomKey()
        assertEquals(32, key.size)
        val b64 = ScanDropCrypto.encodeBase64Url(key)
        assertTrue(ScanDropCrypto.decodeBase64Url(b64).contentEquals(key))

        val plain = "你好 Airhand ScanDrop https://drop.example.com/?room=abc12345".toByteArray(Charsets.UTF_8)
        val encPayload = ScanDropCrypto.encryptPayloadJson(key, plain)
        assertTrue(encPayload.getBoolean("enc"))
        val decPlain = ScanDropCrypto.decryptPayloadJson(key, encPayload)
        assertTrue(decPlain.contentEquals(plain))

        val (iv, ct) = ScanDropCrypto.encryptBytes(key, plain)
        val frame = ScanDropCrypto.packChunkFrame("and-42", 7, iv, ct)
        val unpacked = ScanDropCrypto.unpackChunkFrame(frame)
        assertEquals("and-42", unpacked.transferId)
        assertEquals(7, unpacked.chunkIndex)
        assertTrue(unpacked.iv.contentEquals(iv))
        assertTrue(ScanDropCrypto.decryptBytes(key, unpacked.iv, unpacked.cipher).contentEquals(plain))

        val ws = ScanDropCrypto.buildWsUrl("https://drop.example.com", "AbCd1234", "Pixel 9")
        assertEquals("wss://drop.example.com/ws?room=abcd1234&device=Pixel%209&kind=mobile", ws)
    }

    @Test
    fun accountInvitesRequireMatchingRoomAndKey() {
        val id = "0123456789abcdef0123456789abcdef"
        val key = ScanDropCrypto.encodeBase64Url(ScanDropCrypto.randomKey())
        val invite = QrInvite.parse("https://drop.example.com/?room=$id&account=1#k=$key") as AirhandInvite.ScanDropRoom
        assertTrue(ScanDropCrypto.matchesAccountInvite(invite, id, key))
        assertTrue(ScanDropCrypto.matchesAccountInvite(invite.copy(keyB64 = "$key="), id, key))
        assertTrue(!ScanDropCrypto.matchesAccountInvite(invite, id.reversed(), key))
        assertTrue(!ScanDropCrypto.matchesAccountInvite(invite, id, "other"))
        assertTrue(!ScanDropCrypto.matchesAccountInvite(invite.copy(accountRoom = false), id, key))
    }

    @Test
    fun unsupportedLengthsHaveNoQr() {
        assertTrue(QrCode.encodeMatrix("").isEmpty())
        assertTrue(QrCode.encodeMatrix("x".repeat(2954)).isEmpty())
        assertTrue(QrCode.encodeMatrix("云".repeat(985)).isEmpty())
    }

    @Test
    fun builtInDecoderReadsEncodedQrInvites() {
        val samples = listOf(
            QrInvite.formatServer("relay.example.com:4433", sampleFp, "家中中转"),
            QrInvite.formatDevice("234567", "891011", "办公室电脑", "relay.example.com:4433", sampleFp),
            QrInvite.formatWebDav("https://dav.example.com/airhand/", "alice", "p@ss&1", "sync.json"),
            QrInvite.formatScanDropServer("https://drop.example.com/"),
            "https://drop.example.com/?room=abcd1234#k=secret_key_99",
            "https://drop.example.com/?room=0123456789abcdef0123456789abcdef&account=1#k=" + "x".repeat(43),
            "https://drop.example.com/" + "p".repeat(590) + "/?room=abcd1234#k=" + "y".repeat(43),
            "云枢".repeat(101),
            "x".repeat(2953),
            QrInvite.formatDevice(
                code = "234567",
                pairing = "891011",
                name = "办公室电脑",
                sdRoom = "ab12cd34",
                sdKey = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef0123456789_",
            ),
            "airhand://auth?id=qr_AbCdEf1234567890_xyz",
        )
        for (uri in samples) {
            val matrix = QrCode.encodeMatrix(uri)
            val n = matrix.size
            val quiet = 4
            val scale = 4
            val side = (n + quiet * 2) * scale
            val luma = ByteArray(side * side) { 0xFF.toByte() }
            for (y in 0 until n) {
                for (x in 0 until n) {
                    if (!matrix[y][x]) continue
                    val px0 = (x + quiet) * scale
                    val py0 = (y + quiet) * scale
                    for (dy in 0 until scale) {
                        val rowOffset = (py0 + dy) * side + px0
                        for (dx in 0 until scale) {
                            luma[rowOffset + dx] = 0x00
                        }
                    }
                }
            }
            val decoded = QrDecoder.decodeLuma(luma, side, side, tryGlobalFallback = true)
            assertEquals("Failed round-trip for $uri", uri, decoded)
        }
    }
}
