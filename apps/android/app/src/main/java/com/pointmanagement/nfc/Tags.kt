package com.pointmanagement.nfc

import android.nfc.NdefMessage
import android.nfc.NdefRecord
import android.nfc.Tag
import android.nfc.tech.Ndef
import android.nfc.tech.NdefFormatable
import android.nfc.tech.NfcA
import java.io.IOException

/**
 * Reading and writing the sealed participant payload on a chip.
 *
 * The payload lives in one NDEF record of our own MIME type. It holds no
 * name, only the participant code sealed with AES-GCM
 * (crates/core/src/chip.rs), so a generic NFC app shows random bytes.
 *
 * Chips normally come NDEF-formatted, or Android offers to format them. Some
 * NTAG-compatible chips arrive blank and a phone offers neither: Android
 * lists only NfcA (ATQA 0x0044, SAK 0x00). Those are NFC Forum Type 2
 * chips, so the app formats and reads them itself with the Type 2 commands
 * (see [Type2]).
 */
object Tags {
    const val MIME = "application/vnd.pointmanagement.tag"

    /**
     * Reads chip payload.
     * Tag -> [46 bytes] or null
     */
    fun read(tag: Tag, fresh: Boolean = false): ByteArray? {
        val message = Ndef.get(tag)?.let { ndef ->
            val cached = if (fresh) null else ndef.cachedNdefMessage
            cached ?: try {
                ndef.connect()
                ndef.ndefMessage
            } finally {
                runCatching { ndef.close() }
            }
        } ?: Type2.readMessage(tag) ?: return null
        return payloadOf(message)
    }

    /**
     * Finds our record.
     * NdefMessage(our MIME record) -> [46 bytes]
     */
    private fun payloadOf(message: NdefMessage): ByteArray? =
        message.records.firstOrNull {
            it.tnf == NdefRecord.TNF_MIME_MEDIA && String(it.type, Charsets.US_ASCII) == MIME
        }?.payload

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

        if (NfcA.get(tag) != null) {
            Type2.write(tag, message)
            return
        }

        error("Este chip no admite NFC estándar (NDEF)")
    }
}

/**
 * NFC Forum Type 2 chips (NTAG, Ultralight and compatibles) spoken to
 * directly, for blank ones a phone will not format: memory in 4-byte pages,
 * the capability container (CC) on page 3, and the NDEF message as a TLV
 * (0x03, length, message, 0xFE) from page 4.
 */
internal object Type2 {
    private const val READ: Byte = 0x30
    private const val WRITE: Byte = 0xA2.toByte()
    private const val GET_VERSION: Byte = 0x60
    private const val CC_PAGE = 3
    private const val FIRST_DATA_PAGE = 4
    private const val NDEF_MAGIC: Byte = 0xE1.toByte()

    /**
     * Formats the chip if blank, then writes the message and checks it.
     * (blank NTAG213, our message) -> CC E1 10 12 00, message from page 4
     */
    fun write(tag: Tag, message: NdefMessage) {
        val tlv = tlvOf(message.toByteArray())
        withChip(tag) { a ->
            val cc = readPages(a, CC_PAGE).copyOfRange(0, 4)
            val dataSize = if (cc[0] == NDEF_MAGIC) {
                check(cc[3].toInt() and 0xF0 == 0) { "El chip está protegido contra escritura" }
                (cc[2].toInt() and 0xFF) * 8
            } else {
                check(cc.all { it == 0.toByte() }) { "Este chip no admite NFC estándar (NDEF)" }
                val size = dataSizeOf(a)
                // Version 1.0, size in 8-byte units, read and write allowed.
                writePage(a, CC_PAGE, byteArrayOf(NDEF_MAGIC, 0x10, (size / 8).toByte(), 0x00))
                size
            }
            check(tlv.size <= dataSize) { "El chip es demasiado pequeño" }

            val padded = tlv.copyOf((tlv.size + 3) / 4 * 4)
            for (i in padded.indices step 4) {
                writePage(a, FIRST_DATA_PAGE + i / 4, padded.copyOfRange(i, i + 4))
            }
            // Read it back from the chip itself.
            val back = readRange(a, FIRST_DATA_PAGE, padded.size)
            check(back.contentEquals(padded)) { "El chip no quedó bien grabado" }
        }
    }

    /**
     * Reads the NDEF message of a Type 2 chip Android did not parse.
     * Tag with CC and a message TLV -> NdefMessage, or null
     */
    fun readMessage(tag: Tag): NdefMessage? = runCatching {
        withChip(tag) { a ->
            val cc = readPages(a, CC_PAGE)
            if (cc[0] != NDEF_MAGIC) return@withChip null
            val dataSize = (cc[2].toInt() and 0xFF) * 8
            val data = readRange(a, FIRST_DATA_PAGE, dataSize)
            var i = 0
            while (i < data.size) {
                val type = data[i].toInt() and 0xFF
                if (type == 0x00) { i += 1; continue }          // padding
                if (type == 0xFE) return@withChip null          // end, no message
                var len = data[i + 1].toInt() and 0xFF
                var start = i + 2
                if (len == 0xFF) {
                    len = ((data[i + 2].toInt() and 0xFF) shl 8) or (data[i + 3].toInt() and 0xFF)
                    start = i + 4
                }
                if (type == 0x03) return@withChip NdefMessage(data.copyOfRange(start, start + len))
                i = start + len
            }
            null
        }
    }.getOrNull()

    /** Connects, runs, always closes. */
    private fun <T> withChip(tag: Tag, body: (NfcA) -> T): T {
        val a = NfcA.get(tag) ?: throw IOException("Este chip no admite NFC estándar (NDEF)")
        a.connect()
        try {
            return body(a)
        } finally {
            runCatching { a.close() }
        }
    }

    /**
     * How many data bytes the chip holds: from GET_VERSION, or, if it does
     * not answer, by checking that the last data page of an NTAG213 reads.
     * NTAG213 -> 144
     */
    private fun dataSizeOf(a: NfcA): Int {
        val version = runCatching { a.transceive(byteArrayOf(GET_VERSION)) }.getOrNull()
        if (version != null && version.size >= 8) {
            when (version[6].toInt() and 0xFF) {
                0x0F -> return 144          // NTAG213
                0x11 -> return 504          // NTAG215
                0x13 -> return 888          // NTAG216
                0x0E -> return 128          // Ultralight EV1 (MF0UL21)
                0x0B -> return 48           // Ultralight EV1 (MF0UL11)
            }
        } else {
            // A chip that refuses a command may need a fresh connection.
            runCatching { a.close() }
            a.connect()
        }
        // Pages 4..39 are NTAG213's 144 data bytes.
        return if (runCatching { readPages(a, 39) }.isSuccess) 144 else 48
    }

    /** READ returns 4 pages (16 bytes) from `page`. */
    private fun readPages(a: NfcA, page: Int): ByteArray {
        val r = a.transceive(byteArrayOf(READ, page.toByte()))
        if (r.size < 16) throw IOException("El chip no respondió bien")
        return r
    }

    private fun readRange(a: NfcA, firstPage: Int, bytes: Int): ByteArray {
        val out = java.io.ByteArrayOutputStream()
        var page = firstPage
        while (out.size() < bytes) {
            out.write(readPages(a, page))
            page += 4
        }
        return out.toByteArray().copyOf(bytes)
    }

    private fun writePage(a: NfcA, page: Int, data: ByteArray) {
        a.transceive(byteArrayOf(WRITE, page.toByte()) + data)
    }

    /** 0x03, length, message, 0xFE terminator. */
    private fun tlvOf(ndef: ByteArray): ByteArray {
        val head = if (ndef.size < 0xFF) byteArrayOf(0x03, ndef.size.toByte())
        else byteArrayOf(0x03, 0xFF.toByte(), (ndef.size shr 8).toByte(), ndef.size.toByte())
        return head + ndef + byteArrayOf(0xFE.toByte())
    }
}
