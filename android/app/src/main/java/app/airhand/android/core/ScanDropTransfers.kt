package app.airhand.android.core

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull
import java.io.File
import java.io.FileOutputStream
import java.util.TreeMap

/** Mutations are serialized by the room lock. A send can await its own reply without holding it. */
internal class ScanDropTransfers {
    val offers = linkedMapOf<String, ScanDropClient.FileInvitation>()
    val incoming = mutableMapOf<String, IncomingFile>()
    val outgoing = mutableMapOf<String, Delivery>()

    class IncomingFile(
        val offer: ScanDropClient.FileInvitation,
        val tempFile: File,
        val out: FileOutputStream,
    ) {
        @Volatile var lastProgressMs = 0L
        var receivedBytes = 0L
        var nextContiguous = 0
        val oos = TreeMap<Int, ByteArray>()

        @Synchronized
        fun discard() {
            runCatching { out.close() }
            tempFile.delete()
        }
    }

    class Delivery(val peer: String, private val totalChunks: Int) {
        val accepted = CompletableDeferred<Boolean>()
        private val acknowledged = MutableStateFlow(0)
        private var chunkAcks = false

        fun accept(withAcks: Boolean) {
            if (accepted.isCompleted) return
            chunkAcks = withAcks
            accepted.complete(true)
        }

        fun cancel() {
            acknowledged.value = -1
            accepted.complete(false)
        }

        fun acknowledge(index: Int) {
            val count = acknowledged.value
            if (chunkAcks && count >= 0 && index in count until totalChunks) acknowledged.value = index + 1
        }

        // A rolling 1 MiB window also bounds the receiving WebView's work queue.
        // Older receivers don't advertise acknowledgements and retain ordered delivery.
        suspend fun awaitProgress(sent: Int, final: Boolean = false): Boolean {
            val required = if (final) sent else sent - 31
            val count = acknowledged.value
            if (count < 0) return false
            if (!chunkAcks || count >= required) return true
            return withTimeoutOrNull(15_000L) {
                acknowledged.first { it < 0 || it >= required } >= required
            } ?: false
        }
    }

    fun retainPeers(online: Set<String>) {
        offers.values.removeAll { it.sender !in online }
        outgoing.values.removeAll {
            if (it.peer in online) return@removeAll false
            it.cancel()
            true
        }
        incoming.values.removeAll {
            if (it.offer.sender in online) return@removeAll false
            it.discard()
            true
        }
    }
}
