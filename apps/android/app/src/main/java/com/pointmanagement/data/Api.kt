package com.pointmanagement.data

import android.os.SystemClock
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import uniffi.pm_ffi.decodeError
import uniffi.pm_ffi.decodeErrorCode
import uniffi.pm_ffi.protocolVersion
import java.io.IOException
import java.util.concurrent.TimeUnit

private val MSGPACK = "application/msgpack".toMediaType()

/** A reply the server actually sent, successful or "not modified". */
class Reply(
    val code: Int,
    val body: ByteArray,
    /**
     * Time since boot when the request left and when the answer arrived: the
     * clock that never jumps, so a changed phone clock cannot move tap times.
     */
    val sentAtMs: Long,
    val receivedAtMs: Long,
    /** Server clock from the `x-pm-server-time` header. */
    val serverTimeMs: Long?,
    val etag: String?,
) {
    val notModified: Boolean get() = code == 304
}

/** The server refused the request. [message] is Spanish, fit for staff. */
class ApiException(val code: Int, val errorCode: String, message: String) : Exception(message) {
    val sessionGone: Boolean get() = code == 401 && errorCode == "unauthorized"
    val mustUpdate: Boolean get() = code == 426
}

/**
 * Thin HTTP client. The protocol lives in Rust; this only moves bytes.
 *
 * One OkHttpClient, so every request reuses the same HTTP/2 connection:
 * on a weak signal a new TLS handshake costs far more than a scan
 * (section 3 of the plan, "Working on a slow connection").
 */
class Api(private val baseUrl: String) {
    @Volatile
    var token: String? = null

    private val http = OkHttpClient.Builder()
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .writeTimeout(30, TimeUnit.SECONDS)
        // Keeps the connection warm between scans.
        .pingInterval(20, TimeUnit.SECONDS)
        .retryOnConnectionFailure(true)
        .build()

    /**
     * For the change stream, which stays open. The server sends a keep-alive
     * every 20 s, so a minute of silence means the connection died quietly,
     * as it does when a phone changes network, and it is reopened.
     */
    private val streaming = http.newBuilder().readTimeout(60, TimeUnit.SECONDS).build()

    private val protocol = protocolVersion().toString()

    /**
     * Streams server events.
     * "/v1/events" -> onEvent("change", "scores")
     */
    suspend fun events(path: String, onEvent: (event: String, data: String) -> Unit) =
        withContext(Dispatchers.IO) {
            val builder = Request.Builder()
                .url(baseUrl.trimEnd('/') + path)
                .header("x-pm-protocol", protocol)
            token?.let { builder.header("authorization", "Bearer $it") }
            val call = streaming.newCall(builder.build())
            // Reading blocks the thread; cancelling the coroutine must close the socket.
            val closer = coroutineContext[Job]?.invokeOnCompletion { call.cancel() }
            try {
                call.execute().use { resp ->
                    if (!resp.isSuccessful) {
                        val bytes = resp.body.bytes()
                        throw ApiException(resp.code, decodeErrorCode(bytes), decodeError(bytes))
                    }
                    val source = resp.body.source()
                    var event = ""
                    var data = ""
                    while (true) {
                        val line = source.readUtf8Line() ?: break
                        when {
                            line.isEmpty() -> {
                                if (event.isNotEmpty()) onEvent(event, data)
                                event = ""
                                data = ""
                            }
                            line.startsWith("event:") -> event = line.substring(6).trim()
                            line.startsWith("data:") -> data = line.substring(5).trim()
                        }
                    }
                }
            } finally {
                closer?.dispose()
            }
        }

    /**
     * Sends GET request.
     * "/v1/churches" -> Reply(body = [bytes])
     */
    suspend fun get(path: String, etag: String? = null): Reply = call(path, null, etag)

    /**
     * Sends POST request.
     * ("/v1/scans", [bytes]) -> Reply(body = [bytes])
     */
    suspend fun post(path: String, body: ByteArray?): Reply = call(path, body ?: ByteArray(0), null)

    /**
     * Performs HTTP call.
     * ("/v1/me", null, null) -> Reply (throws ApiException on 4xx)
     */
    private suspend fun call(path: String, body: ByteArray?, etag: String?): Reply =
        withContext(Dispatchers.IO) {
            val builder = Request.Builder()
                .url(baseUrl.trimEnd('/') + path)
                .header("x-pm-protocol", protocol)
            token?.let { builder.header("authorization", "Bearer $it") }
            etag?.let { builder.header("if-none-match", it) }
            if (body != null) builder.post(body.toRequestBody(MSGPACK)) else builder.get()

            val sent = SystemClock.elapsedRealtime()
            http.newCall(builder.build()).execute().use { resp ->
                val bytes = resp.body.bytes()
                val received = SystemClock.elapsedRealtime()
                if (!resp.isSuccessful && resp.code != 304) {
                    throw ApiException(resp.code, decodeErrorCode(bytes), decodeError(bytes))
                }
                Reply(
                    code = resp.code,
                    body = bytes,
                    sentAtMs = sent,
                    receivedAtMs = received,
                    serverTimeMs = resp.header("x-pm-server-time")?.toLongOrNull(),
                    etag = resp.header("etag"),
                )
            }
        }
}
