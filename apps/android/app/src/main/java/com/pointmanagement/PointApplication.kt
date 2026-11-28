package com.pointmanagement

import android.app.Application
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import com.pointmanagement.data.Api
import com.pointmanagement.data.Controller
import com.pointmanagement.data.SessionStore
import com.pointmanagement.data.Sounds
import uniffi.pm_ffi.ChipKeyInput
import uniffi.pm_ffi.Scanner
import java.io.File

/**
 * Owns the one [Controller] for the process, so the outbox has a single
 * SQLite writer and the send loop survives screen rotations.
 */
class PointApplication : Application() {

    lateinit var controller: Controller
        private set

    /**
     * Sets up app.
     * process start -> Controller ready
     */
    override fun onCreate() {
        super.onCreate()

        // filesDir, not external storage: SQLite in WAL mode needs locking
        // that external volumes do not reliably provide.
        val outbox = File(filesDir, "outbox.db")
        val scanner = Scanner.open(outbox.absolutePath, chipKeys())

        controller = Controller(
            scanner = scanner,
            api = Api(BuildConfig.SERVER_URL),
            store = SessionStore(this),
            sounds = Sounds(),
        )

        // Every time the app leaves the screen it locks, so a participant
        // who picks up a staff phone cannot score themselves, and it stops
        // checking the server for what only the screen needs.
        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            /**
             * Resumes on screen.
             * app comes back -> controller.onShown()
             */
            override fun onStart(owner: LifecycleOwner) = controller.onShown()

            /**
             * Locks on background.
             * app leaves screen -> controller.onHidden()
             */
            override fun onStop(owner: LifecycleOwner) = controller.onHidden()
        })
    }

    /**
     * Reads build key.
     * CHIP_KEY "00ff...ab" -> [ChipKeyInput(v1, 32 bytes)]
     */
    private fun chipKeys(): List<ChipKeyInput> {
        val hex = BuildConfig.CHIP_KEY
        if (hex.length != 64) return emptyList()
        val key = hex.chunked(2).map { it.toInt(16).toByte() }.toByteArray()
        return listOf(ChipKeyInput(BuildConfig.CHIP_KEY_VERSION.toUByte(), key))
    }
}
