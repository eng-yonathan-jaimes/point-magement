package com.pointmanagement.data

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import uniffi.pm_ffi.FfiException
import uniffi.pm_ffi.MemberView
import uniffi.pm_ffi.PointClient
import uniffi.pm_ffi.RejectionView

private val MSGPACK = "application/msgpack".toMediaType()
private const val PROTOCOL_VERSION = "1.0"

/** What one sync round accomplished. */
data class SyncReport(
    val pushed: Int,
    val pulled: Int,
    val rejected: List<RejectionView>,
    val watermark: Long,
)

/** Everything that can go wrong that the UI has to distinguish. */
sealed class SyncFailure(message: String) : Exception(message) {
    /** The server could not be reached. Retrying later is reasonable. */
    class Unreachable(cause: String) : SyncFailure("could not reach the server: $cause")

    /** The server answered, unhappily. Retrying the same bytes will not help. */
    class Refused(val status: Int) : SyncFailure("server returned $status")
}

/**
 * Posts MessagePack bodies to the sync endpoints.
 *
 * Deliberately thin. The protocol lives in Rust; this only moves bytes.
 */
class SyncTransport(
    private val http: OkHttpClient,
    private val baseUrl: String,
) {
    fun post(path: String, body: ByteArray): ByteArray {
        val request = Request.Builder()
            .url(baseUrl.trimEnd('/') + path)
            .header("x-pm-protocol", PROTOCOL_VERSION)
            .post(body.toRequestBody(MSGPACK))
            .build()

        val response = try {
            http.newCall(request).execute()
        } catch (e: java.io.IOException) {
            throw SyncFailure.Unreachable(e.message ?: e::class.java.simpleName)
        }

        response.use {
            if (!it.isSuccessful) throw SyncFailure.Refused(it.code)
            return it.body.bytes()
        }
    }
}

/**
 * The app's view of the local store.
 *
 * Every call here is blocking on the Rust side, so all of them hop to
 * [Dispatchers.IO]. The calls themselves are short; the long one is the
 * HTTP request inside [sync], and no lock is held across it because the
 * Rust client releases its lock between the four sync calls.
 */
class PointRepository(
    private val client: PointClient,
    private val transport: SyncTransport,
) {
    suspend fun deviceId(): String = io { client.deviceId() }

    suspend fun members(): List<MemberView> = io { client.members() }

    suspend fun hasPending(): Boolean = io { client.hasPending() }

    suspend fun register(displayName: String): String =
        io { client.register(displayName, null) }

    suspend fun earn(member: String, amount: UInt, reason: String): String =
        io { client.earn(member, amount, reason) }

    suspend fun spend(member: String, amount: UInt, reason: String): String =
        io { client.spend(member, amount, reason) }

    suspend fun adjust(member: String, delta: Long, reason: String): String =
        io { client.adjust(member, delta, reason) }

    suspend fun deactivate(member: String, reason: String?): String =
        io { client.deactivate(member, reason) }

    /**
     * Push what is queued, then pull until caught up.
     *
     * Push comes first. Pulling first would fold remote events on top of
     * local ones the server has not seen, so a spend checked against the
     * result would have been validated against a state no server held.
     */
    suspend fun sync(): SyncReport = io {
        var pushed = 0
        var pulled = 0
        var rejected: List<RejectionView> = emptyList()
        var watermark = 0L

        client.nextPushBody()?.let { body ->
            val answer = transport.post("/v1/sync/push", body)
            val summary = client.onPushResponse(answer)
            pushed = summary.accepted.toInt()
            rejected = summary.rejected
        }

        while (true) {
            val answer = transport.post("/v1/sync/pull", client.nextPullBody())
            val summary = client.onPullResponse(answer)
            pulled += summary.applied.toInt()
            watermark = summary.watermark
            if (!summary.more) break
        }

        SyncReport(pushed, pulled, rejected, watermark)
    }

    private suspend inline fun <T> io(crossinline block: () -> T): T =
        withContext(Dispatchers.IO) { block() }
}

/** Message suitable for showing to an operator. */
fun Throwable.operatorMessage(): String = when (this) {
    is FfiException -> message ?: "the request was refused"
    is SyncFailure -> message ?: "sync failed"
    else -> message ?: this::class.java.simpleName
}
