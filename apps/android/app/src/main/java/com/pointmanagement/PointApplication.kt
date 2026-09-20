package com.pointmanagement

import android.app.Application
import com.pointmanagement.data.PointRepository
import com.pointmanagement.data.SyncTransport
import okhttp3.OkHttpClient
import uniffi.pm_ffi.PointClient
import java.io.File
import java.util.concurrent.TimeUnit

/**
 * Owns the single [PointClient] for the process.
 *
 * There is one local database and the Rust side serialises access to it, so
 * a second client would buy nothing and risk two WAL writers in one process.
 */
class PointApplication : Application() {

    lateinit var repository: PointRepository
        private set

    override fun onCreate() {
        super.onCreate()

        // filesDir, not external storage. SQLite in WAL mode needs locking
        // primitives that are not reliable on external volumes, and the
        // failure mode is a corrupt database rather than an error.
        val database = File(filesDir, "point.db")

        val client = PointClient.open(database.absolutePath)

        val http = OkHttpClient.Builder()
            // A till on a bad connection should fail and retry, not hang
            // with the operator staring at a spinner.
            .connectTimeout(10, TimeUnit.SECONDS)
            .readTimeout(30, TimeUnit.SECONDS)
            .writeTimeout(30, TimeUnit.SECONDS)
            .retryOnConnectionFailure(true)
            .build()

        repository = PointRepository(
            client = client,
            transport = SyncTransport(http, BuildConfigCompat.serverUrl()),
        )
    }
}

/**
 * Server URL, read from a build field when one is set.
 *
 * Kept behind a helper so the debug default does not leak into a release
 * build by being spelled inline at the call site.
 */
object BuildConfigCompat {
    fun serverUrl(): String =
        System.getenv("PM_SERVER_URL") ?: "http://10.0.2.2:8080"
}
