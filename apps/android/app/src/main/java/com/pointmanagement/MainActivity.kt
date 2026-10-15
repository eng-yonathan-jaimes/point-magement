package com.pointmanagement

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.nfc.NfcAdapter
import android.nfc.Tag
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_WEAK
import androidx.biometric.BiometricPrompt
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import com.pointmanagement.ui.AppRoot

/**
 * The single screen host. It also owns NFC reader mode: while the app is
 * in front, every chip that comes into range goes straight to the
 * controller, with no button press between scans and no system sound.
 */
// A FragmentActivity because the biometric prompt is hosted in a fragment.
class MainActivity : FragmentActivity(), NfcAdapter.ReaderCallback {

    private val controller get() = (application as PointApplication).controller
    private var nfc: NfcAdapter? = null
    private lateinit var biometric: BiometricPrompt

    /**
     * Compose state, so the "turn on NFC" hint goes away as soon as NFC is
     * switched on, even from the quick settings without leaving the app.
     */
    private var nfcOn by mutableStateOf(false)

    private val nfcStateReceiver = object : BroadcastReceiver() {
        /**
         * Reacts to NFC toggle.
         * NFC turned off -> refreshNfc()
         */
        override fun onReceive(context: Context, intent: Intent) = refreshNfc()
    }

    /**
     * Refreshes NFC state.
     * NFC off -> "Active NFC" shown
     */
    private fun refreshNfc() {
        val on = nfc?.isEnabled == true
        // Reader mode set up while NFC was off does nothing; arm it again.
        if (on && !nfcOn && lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) armReader()
        nfcOn = on
    }

    /**
     * Builds main screen.
     * app opened -> AppRoot on screen
     */
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // A scanning phone must not go dark between participants.
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        nfc = NfcAdapter.getDefaultAdapter(this)
        if (nfc != null) {
            // Exported, because the NFC service sends this as its own system
            // user, not as Android itself, and a non-exported receiver never
            // hears it. Safe: only the system may send this broadcast, and
            // the receiver just re-reads the adapter.
            ContextCompat.registerReceiver(
                this,
                nfcStateReceiver,
                IntentFilter(NfcAdapter.ACTION_ADAPTER_STATE_CHANGED),
                ContextCompat.RECEIVER_EXPORTED,
            )
            // Some phones announce the change late or not at all. While NFC
            // is off and the app is in front, also look twice a second.
            lifecycleScope.launch {
                repeatOnLifecycle(Lifecycle.State.RESUMED) {
                    while (true) {
                        if (!nfcOn) refreshNfc()
                        delay(NFC_POLL_MS)
                    }
                }
            }
        }

        // Cancelling or "Usar código" needs no handling: the code field stays.
        biometric = BiometricPrompt(
            this,
            ContextCompat.getMainExecutor(this),
            object : BiometricPrompt.AuthenticationCallback() {
                /**
                 * Unlocks after biometric.
                 * fingerprint ok -> controller.unlockWithBiometric()
                 */
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    controller.unlockWithBiometric()
                }
            },
        )

        setContent {
            AppRoot(
                controller = controller,
                nfcPresent = nfc != null,
                nfcEnabled = { nfcOn },
                canUseBiometric = ::canUseBiometric,
                onBiometric = ::askBiometric,
            )
        }
    }

    /**
     * Checks biometric available.
     * phone with fingerprint -> true
     */
    private fun canUseBiometric(): Boolean =
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
            BiometricManager.from(this).canAuthenticate(BIOMETRIC_WEAK) == BiometricManager.BIOMETRIC_SUCCESS

    /**
     * Shows biometric prompt.
     * () -> fingerprint/face dialog
     */
    private fun askBiometric() {
        if (!canUseBiometric()) return
        biometric.authenticate(
            BiometricPrompt.PromptInfo.Builder()
                .setTitle("Desbloquear")
                .setSubtitle("Use su huella o su rostro")
                .setNegativeButtonText("Usar código")
                .setAllowedAuthenticators(BIOMETRIC_WEAK)
                .build(),
        )
    }

    /**
     * Resumes NFC reading.
     * app visible -> reader armed
     */
    override fun onResume() {
        super.onResume()
        nfcOn = nfc?.isEnabled == true
        // Re-armed on every resume, which also recovers a reader that got
        // stuck while the app was in the background.
        armReader()
    }

    /**
     * Pauses NFC reading.
     * app hidden -> reader off
     */
    override fun onPause() {
        super.onPause()
        nfc?.disableReaderMode(this)
    }

    /**
     * Cleans up receiver.
     * activity destroyed -> receiver unregistered
     */
    override fun onDestroy() {
        if (nfc != null) unregisterReceiver(nfcStateReceiver)
        super.onDestroy()
    }

    /**
     * Enables NFC reader.
     * () -> reader mode on
     */
    private fun armReader() {
        nfc?.enableReaderMode(this, this, READER_FLAGS, Bundle().apply {
            putInt(NfcAdapter.EXTRA_READER_PRESENCE_CHECK_DELAY, 250)
        })
    }

    /**
     * Passes chip on.
     * Tag -> controller.onTag(tag)
     */
    override fun onTagDiscovered(tag: Tag) {
        controller.onTag(tag)
    }

    private companion object {
        const val NFC_POLL_MS = 500L

        const val READER_FLAGS = NfcAdapter.FLAG_READER_NFC_A or
            NfcAdapter.FLAG_READER_NFC_B or
            NfcAdapter.FLAG_READER_NFC_F or
            NfcAdapter.FLAG_READER_NFC_V or
            NfcAdapter.FLAG_READER_NO_PLATFORM_SOUNDS
    }
}
