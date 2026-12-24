package app.airhand.android.core

import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class ScanDropTransfersTest {
    @get:Rule val folder = TemporaryFolder()

    @Test
    fun leavingPeerOnlyCancelsItsOwnTransfers() = runBlocking {
        val transfers = ScanDropTransfers()
        val saved = folder.newFile("completed.bin")
        fun register(peer: String): ScanDropTransfers.Delivery {
            val offer = ScanDropClient.FileInvitation(peer, peer, "sample.bin", 64L, "application/octet-stream", 1, 0L)
            transfers.offers[peer] = offer
            val partial = folder.newFile("$peer.part")
            transfers.incoming[peer] = ScanDropTransfers.IncomingFile(offer, partial, partial.outputStream())
            return ScanDropTransfers.Delivery(peer, 1).also { transfers.outgoing[peer] = it }
        }
        val left = register("left")
        val online = register("online")
        transfers.retainPeers(setOf("online"))
        assertFalse(withTimeout(1000) { left.accepted.await() })
        assertFalse(online.accepted.isCompleted)
        assertEquals(setOf("online"), transfers.offers.keys)
        assertEquals(setOf("online"), transfers.incoming.keys)
        assertEquals(setOf("online"), transfers.outgoing.keys)
        assertFalse(folder.root.resolve("left.part").exists())
        assertTrue(folder.root.resolve("online.part").exists())
        transfers.retainPeers(emptySet())
        assertFalse(withTimeout(1000) { online.accepted.await() })
        assertFalse(folder.root.resolve("online.part").exists())
        assertTrue(saved.exists())
    }

    @Test
    fun progressWindowIgnoresOldAndOutOfRangeAcksAndWakesOnDisconnect() = runBlocking {
        val delivery = ScanDropTransfers.Delivery("peer", 65)
        delivery.accept(true)
        assertTrue(delivery.awaitProgress(31))
        val window = async(start = CoroutineStart.UNDISPATCHED) { delivery.awaitProgress(32) }
        delivery.acknowledge(65)
        assertFalse(window.isCompleted)
        delivery.acknowledge(0)
        assertTrue(withTimeout(1000) { window.await() })
        delivery.acknowledge(32)
        delivery.acknowledge(1)
        assertTrue(delivery.awaitProgress(64))
        val final = async(start = CoroutineStart.UNDISPATCHED) { delivery.awaitProgress(65, final = true) }
        assertFalse(final.isCompleted)
        delivery.cancel()
        delivery.acknowledge(64)
        assertFalse(withTimeout(1000) { final.await() })
    }

    @Test
    fun endWaitsForLastChunkOnlyIfSupported() = runBlocking {
        val legacy = ScanDropTransfers.Delivery("old", 1)
        legacy.accept(false)
        assertTrue(withTimeout(1000) { legacy.awaitProgress(1, final = true) })
        val current = ScanDropTransfers.Delivery("new", 1)
        current.accept(true)
        val end = async(start = CoroutineStart.UNDISPATCHED) { current.awaitProgress(1, final = true) }
        assertFalse(end.isCompleted)
        current.acknowledge(0)
        assertTrue(withTimeout(1000) { end.await() })
        val empty = ScanDropTransfers.Delivery("empty", 0)
        empty.accept(true)
        assertTrue(empty.awaitProgress(0, final = true))
    }
}
