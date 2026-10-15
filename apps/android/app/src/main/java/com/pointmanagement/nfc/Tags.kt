package com.pointmanagement.nfc

import android.nfc.NdefMessage
import android.nfc.NdefRecord
import android.nfc.Tag
import android.nfc.tech.Ndef
import android.nfc.tech.NdefFormatable

/**
 * Reading and writing the sealed participant payload on a chip.
 *
 * The payload lives in one NDEF record of our own MIME type. It holds no
 * name, only the participant code sealed with AES-GCM
 * (crates/core/src/chip.rs), so a generic NFC app shows random bytes.
 */
object Tags {
    const val MIME = "application/vnd.pointmanagement.tag"

    /**
     * Reads chip payload.
     * Tag -> [46 bytes] or null
     */
    fun read(tag: Tag, fresh: Boolean = false): ByteArray? {
        val ndef = Ndef.get(tag) ?: return null
        val cached = if (fresh) null else ndef.cachedNdefMessage
        val message = cached ?: try {
            ndef.connect()
            ndef.ndefMessage
        } finally {
            runCatching { ndef.close() }
        } ?: return null
        return message.records.firstOrNull {
            it.tnf == NdefRecord.TNF_MIME_MEDIA && String(it.type, Charsets.US_ASCII) == MIME
        }?.payload
    }

    /**
     * Writes chip payload.
     * (Tag, [46 bytes]) -> written (throws if read-only)
     */
    fun write(tag: Tag, payload: ByteArray) {
        val message = NdefMessage(NdefRecord.createMime(MIME, payload))

        Ndef.get(tag)?.let { ndef ->
            ndef.connect()
            try {
                check(ndef.isWritable) { "El chip está protegido contra escritura" }
                check(ndef.maxSize >= message.byteArrayLength) { "El chip es demasiado pequeño" }
                ndef.writeNdefMessage(message)
            } finally {
                runCatching { ndef.close() }
            }
            return
        }

        NdefFormatable.get(tag)?.let { blank ->
            blank.connect()
            try {
                blank.format(message)
            } finally {
                runCatching { blank.close() }
            }
            return
        }

        error("Este chip no admite NFC estándar (NDEF)")
    }
}
