package com.pointmanagement.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.pointmanagement.data.Controller
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

// Pieces several screens share.

/**
 * Loads now, and again whenever the server announces a change to [topics].
 * [reload] gets what changed since it last ran: "all" the first time and
 * after a reconnection. Notices that arrive while it runs are gathered into
 * the next run, so a burst of them costs one reload.
 * (controller, {"churches"}) -> reload({"all"}), then reload({"churches"}) on each change
 */
@Composable
internal fun ReloadOn(
    controller: Controller,
    topics: Set<String>,
    key: Any? = Unit,
    reload: suspend (changed: Set<String>) -> Unit,
) {
    val latest by rememberUpdatedState(reload)
    LaunchedEffect(key) {
        val waiting = MutableStateFlow(setOf("all"))
        launch {
            controller.changes.filter { it == "all" || it in topics }.collect { topic -> waiting.update { it + topic } }
        }
        waiting.collect { changed ->
            if (changed.isEmpty()) return@collect
            waiting.value = emptySet()
            latest(changed)
        }
    }
}

/**
 * Shows error text.
 * "Sin conexión" -> red text, null -> nothing
 */
@Composable
internal fun ErrorText(error: String?) {
    if (error != null) Text(error, color = Bad, modifier = Modifier.padding(vertical = 4.dp))
}

/**
 * The full-width card lists and forms sit on.
 * (border = Accent) { .. } -> outlined card
 */
@Composable
internal fun Panel(
    modifier: Modifier = Modifier,
    color: Color = MaterialTheme.colorScheme.surface,
    border: BorderStroke? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = color),
        border = border,
        modifier = modifier.fillMaxWidth(),
        content = content,
    )
}

/**
 * Small capitals above a section.
 * "Historial" -> "HISTORIAL"
 */
@Composable
internal fun SectionLabel(text: String, modifier: Modifier = Modifier, color: Color = Muted) {
    Text(text.uppercase(), fontSize = 12.sp, fontWeight = FontWeight.Bold, color = color, modifier = modifier)
}

/** Common reasons for cancelling a scan, one tap each. */
private val CancelReasons = listOf("Camiseta equivocada", "Escaneo por error", "Actividad equivocada")

/**
 * Asks why before cancelling a scan; the reason is kept in the ledger.
 * Common reasons are one tap, and anything can be typed.
 * ("Ana perderá 10 puntos…") -> onConfirm("Camiseta equivocada")
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun CancelScanDialog(message: String, onConfirm: (String) -> Unit, onDismiss: () -> Unit) {
    var reason by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("¿Anular este registro?") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(message)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    CancelReasons.forEach { s -> SuggestionChip(onClick = { reason = s }, label = { Text(s) }) }
                }
                OutlinedTextField(
                    value = reason,
                    onValueChange = { reason = it.take(200) },
                    label = { Text("Motivo") },
                    singleLine = true,
                )
            }
        },
        confirmButton = {
            Button(
                enabled = reason.isNotBlank(),
                onClick = { onConfirm(reason) },
                colors = ButtonDefaults.buttonColors(containerColor = Bad),
            ) { Text("Anular", color = Color.White) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Volver") } },
    )
}

// ------------------------------------------------------------------ times

/**
 * Times are shown on the event's own clock, Bogotá [decision 16], whatever
 * zone the phone is set to, as the web panel does.
 */
private val EventZone: TimeZone = TimeZone.getTimeZone("America/Bogota")

/**
 * A formatter on the event's clock, in Spanish.
 * "h:mm a" -> 1700000000000 formats as "3:42 p. m."
 */
private fun eventFormat(pattern: String) =
    SimpleDateFormat(pattern, Locale.forLanguageTag("es-CO")).apply { timeZone = EventZone }

private val timeFormat = eventFormat("h:mm a")
private val dateTimeFormat = eventFormat("EEE d MMM, h:mm a")

/**
 * Formats clock time.
 * 1700000000000 -> "3:42 p. m."
 */
internal fun clock(ms: Long?): String = ms?.let { timeFormat.format(Date(it)) } ?: ""

/**
 * Formats date and time.
 * 1700000000000 -> "mar. 14 nov., 3:42 p. m."
 */
internal fun dateTime(ms: Long): String = dateTimeFormat.format(Date(ms))

/**
 * Describes elapsed time; [now] is the server's, so a phone set to the
 * wrong time still counts right.
 * 12 minutes ago -> "hace 12 min"
 */
internal fun elapsed(since: Long?, now: Long): String {
    if (since == null) return ""
    val mins = ((now - since) / 60_000).coerceAtLeast(0)
    return when {
        mins < 1 -> "hace un momento"
        mins < 60 -> "hace $mins min"
        else -> "hace ${mins / 60} h ${mins % 60} min"
    }
}
