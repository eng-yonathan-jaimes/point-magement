package com.pointmanagement.data

import android.media.AudioManager
import android.media.ToneGenerator

/**
 * Distinct sounds, so staff know the result without looking at the screen.
 * The system NFC sound is turned off in reader mode; these replace it.
 */
class Sounds {
    private val tones = runCatching { ToneGenerator(AudioManager.STREAM_NOTIFICATION, 90) }.getOrNull()

    /**
     * Beeps for read.
     * () -> short ack tone
     */
    fun read() = play(ToneGenerator.TONE_PROP_ACK, 120)

    /**
     * Beeps for duplicate.
     * () -> 300 ms nack tone
     */
    fun duplicate() = play(ToneGenerator.TONE_PROP_NACK, 300)

    /**
     * Beeps for error.
     * () -> 400 ms error tone
     */
    fun error() = play(ToneGenerator.TONE_SUP_ERROR, 400)

    /**
     * Plays a tone.
     * (TONE_PROP_ACK, 120) -> 120 ms beep
     */
    private fun play(tone: Int, ms: Int) {
        runCatching { tones?.startTone(tone, ms) }
    }
}
