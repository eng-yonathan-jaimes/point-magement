package com.pointmanagement.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.pointmanagement.data.AppState
import com.pointmanagement.data.CardStatus
import com.pointmanagement.data.Controller
import com.pointmanagement.data.Input
import com.pointmanagement.data.ScanCard
import com.pointmanagement.data.Tab
import kotlinx.coroutines.delay
import uniffi.pm_ffi.ActivityScreen
import uniffi.pm_ffi.NumberView
import uniffi.pm_ffi.PermissionView
import uniffi.pm_ffi.ProgramItemView
import uniffi.pm_ffi.RunStateView
import uniffi.pm_ffi.TeamBoardView
import uniffi.pm_ffi.TeamCardView

/**
 * Shows home screen.
 * AppState -> tabs and current pane
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen(state: AppState, controller: Controller, nfcPresent: Boolean, nfcEnabled: () -> Boolean) {
    val activity = state.activity
    val canControl = state.can(PermissionView.MANAGE_SCHEDULE)
    val canRegister = state.can(PermissionView.REGISTER_PARTICIPANTS)
    val canManual = state.can(PermissionView.MANUAL_POINTS)

    // Each person sees the sections their permissions allow; the server
    // checks the same permissions on every call anyway.
    val tabs = buildList {
        add(Tab.SCAN)
        if (canControl) add(Tab.LIVE)
        add(Tab.BOARD)
        if (canRegister || canManual) add(Tab.PEOPLE)
        if (canRegister) add(Tab.CHURCHES)
    }
    val tab = state.tab.takeIf { it in tabs } ?: Tab.SCAN

    Column(Modifier.fillMaxSize()) {
        TopAppBar(
            title = {
                Column {
                    Text(if (tab == Tab.SCAN) activity?.name ?: "Sin actividad en curso" else tabTitle(tab), maxLines = 1)
                    Text(
                        text = when {
                            !state.online -> "Sin conexión · ${state.pending} por enviar"
                            state.pending > 0 -> "${state.pending} por enviar"
                            tab == Tab.SCAN -> activity?.stageName ?: "Al día"
                            else -> activity?.let { "En curso: ${it.name}" } ?: "Nada en curso"
                        },
                        fontSize = 13.sp,
                        maxLines = 1,
                        color = if (!state.online || state.pending > 0) Warn else MaterialTheme.colorScheme.onSurface,
                    )
                }
            },
            actions = {
                TextButton(onClick = { controller.logout() }) { Text("Salir") }
            },
        )

        Box(Modifier.weight(1f)) {
            when (tab) {
                Tab.SCAN -> when (activity?.screen) {
                    null -> Idle(controller, state.online)
                    ActivityScreen.SCAN -> ScanPane(state, controller, nfcPresent, nfcEnabled)
                    ActivityScreen.TEAM -> TeamPane(state.board, state.busy, controller)
                }
                Tab.LIVE -> LiveScreen(controller, canControl)
                Tab.BOARD -> BoardScreen(controller)
                Tab.PEOPLE -> PeopleScreen(controller, canRegister, canManual)
                Tab.CHURCHES -> ChurchesScreen(controller)
            }
        }

        if (tabs.size > 1) {
            NavigationBar {
                tabs.forEach { t ->
                    NavigationBarItem(
                        selected = t == tab,
                        onClick = { controller.setTab(t) },
                        icon = { Icon(tabIcon(t), contentDescription = null) },
                        label = { Text(tabLabel(t), maxLines = 1, softWrap = false) },
                    )
                }
            }
        }
    }
}

/**
 * Labels a tab.
 * Tab.BOARD -> "Tabla"
 */
private fun tabLabel(tab: Tab) = when (tab) {
    Tab.SCAN -> "Registrar"
    Tab.LIVE -> "En vivo"
    Tab.BOARD -> "Tabla"
    Tab.PEOPLE -> "Personas"
    Tab.CHURCHES -> "Iglesias"
}

/**
 * Titles a tab.
 * Tab.BOARD -> "Tabla de posiciones"
 */
private fun tabTitle(tab: Tab) = when (tab) {
    Tab.SCAN -> "Registrar"
    Tab.LIVE -> "En vivo"
    Tab.BOARD -> "Tabla de posiciones"
    Tab.PEOPLE -> "Participantes"
    Tab.CHURCHES -> "Iglesias"
}

/**
 * Picks tab icon.
 * Tab.PEOPLE -> Icons.Filled.Person
 */
private fun tabIcon(tab: Tab): ImageVector = when (tab) {
    Tab.SCAN -> Icons.Filled.CheckCircle
    Tab.LIVE -> Icons.Filled.PlayArrow
    Tab.BOARD -> Icons.Filled.Star
    Tab.PEOPLE -> Icons.Filled.Person
    Tab.CHURCHES -> Icons.Filled.Home
}

/**
 * Shows idle state.
 * online, nothing running -> "Conectado · esperando la siguiente actividad"
 */
@Composable
private fun Idle(controller: Controller, online: Boolean) {
    // What comes next, from the program, so staff know what to get ready for.
    var next by remember { mutableStateOf<Pair<String, ProgramItemView>?>(null) }
    ReloadOn(controller, setOf("schedule", "activity")) {
        controller.admin.attempt {
            next = controller.admin.program().firstNotNullOfOrNull { stage ->
                stage.items.firstOrNull { it.state == RunStateView.PENDING }?.let { stage.name to it }
            }
        }
    }

    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 32.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        WaitingBadge(online)
        Spacer(Modifier.height(24.dp))
        Text(
            "No hay actividad en curso",
            fontSize = 24.sp,
            fontWeight = FontWeight.SemiBold,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(8.dp))
        Text(
            "La pantalla cambiará sola cuando el administrador inicie la siguiente.",
            fontSize = 16.sp,
            lineHeight = 22.sp,
            color = Muted,
            textAlign = TextAlign.Center,
            modifier = Modifier.widthIn(max = 300.dp),
        )

        next?.let { (stage, item) ->
            Spacer(Modifier.height(32.dp))
            Card(
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                border = BorderStroke(1.dp, Accent.copy(alpha = 0.5f)),
                modifier = Modifier.widthIn(max = 340.dp).fillMaxWidth(),
            ) {
                Column(
                    Modifier.fillMaxWidth().padding(vertical = 16.dp, horizontal = 20.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text("SIGUIENTE", fontSize = 12.sp, fontWeight = FontWeight.Bold, letterSpacing = 1.5.sp, color = Accent)
                    Text(item.name, fontSize = 20.sp, fontWeight = FontWeight.Bold, textAlign = TextAlign.Center)
                    Text(
                        listOfNotNull(stage, item.plannedStartMs?.let { "prevista a las ${clock(it)}" }).joinToString(" · "),
                        color = Muted,
                        textAlign = TextAlign.Center,
                    )
                }
            }
        }

        Spacer(Modifier.height(32.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(8.dp).background(if (online) Ok else Warn, CircleShape))
            Spacer(Modifier.width(8.dp))
            Text(
                if (online) "Conectado · esperando la siguiente actividad" else "Sin conexión · se pondrá al día con la señal",
                fontSize = 13.sp,
                color = Muted,
            )
        }
    }
}

/**
 * Shows waiting badge.
 * online = false -> "Sin conexión" badge
 */
@Composable
private fun WaitingBadge(online: Boolean) {
    val color = if (online) Accent else Muted
    val pulse = rememberInfiniteTransition(label = "waiting")
    val scale by pulse.animateFloat(1f, 1.45f, infiniteRepeatable(tween(1800), RepeatMode.Restart), label = "scale")
    val fade by pulse.animateFloat(0.35f, 0f, infiniteRepeatable(tween(1800), RepeatMode.Restart), label = "fade")

    Box(Modifier.size(132.dp), contentAlignment = Alignment.Center) {
        if (online) {
            Box(
                Modifier
                    .size(88.dp)
                    .graphicsLayer {
                        scaleX = scale
                        scaleY = scale
                        alpha = fade
                    }
                    .background(color, CircleShape),
            )
        }
        Box(
            Modifier
                .size(88.dp)
                .background(color.copy(alpha = 0.14f), CircleShape)
                .border(2.dp, color, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Icon(Icons.Filled.PlayArrow, contentDescription = null, tint = color, modifier = Modifier.size(44.dp))
        }
    }
}

// ------------------------------------------------------------------ scanning

private val inputs = listOf(Input.CHIP to "Chip", Input.QR to "Código QR", Input.TYPED to "Número")

/**
 * Shows scan pane.
 * activity running -> NFC/QR/typed input + result
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ScanPane(state: AppState, controller: Controller, nfcPresent: Boolean, nfcEnabled: () -> Boolean) {
    // Undoing a scan takes points away, so it needs the manual-points permission [decision 4].
    val canCancel = state.can(PermissionView.MANUAL_POINTS)
    var cancelAsk by remember { mutableStateOf<ScanCard?>(null) }
    val cancelFor = { card: ScanCard ->
        if (canCancel && card.status == CardStatus.OK) ({ cancelAsk = card }) else null
    }

    Column(Modifier.fillMaxSize()) {
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp)) {
            inputs.forEachIndexed { i, (input, label) ->
                SegmentedButton(
                    selected = state.input == input,
                    onClick = { controller.setInput(input) },
                    shape = SegmentedButtonDefaults.itemShape(i, inputs.size),
                ) { Text(label, maxLines = 1) }
            }
        }
        val results = @Composable {
            LazyColumn(
                Modifier.fillMaxSize().padding(horizontal = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(state.cards, key = { it.id }) { ResultCard(it, onCancel = cancelFor(it)) }
            }
        }
        when (state.input) {
            Input.CHIP -> {
                val hint = when {
                    !nfcPresent -> "Este teléfono no tiene NFC. Use «Código QR» o «Número»."
                    !nfcEnabled() -> "Active NFC en los ajustes del teléfono."
                    else -> "Acerque el chip de la camiseta"
                }
                Text(hint, Modifier.padding(16.dp), style = MaterialTheme.typography.titleMedium)
                results()
            }
            Input.QR -> {
                Box(Modifier.fillMaxWidth().height(260.dp)) {
                    QrScanner(onCode = { controller.onQr(it) }, modifier = Modifier.fillMaxSize())
                    // A way out right where the eyes are, as well as the switch above.
                    Button(
                        onClick = { controller.setInput(if (nfcPresent) Input.CHIP else Input.TYPED) },
                        modifier = Modifier.align(Alignment.TopEnd).padding(8.dp),
                    ) { Text("Cerrar cámara") }
                }
                results()
            }
            // The keypad needs the room, so only the latest result shows, above it.
            Input.TYPED -> TypedEntry(controller, latest = state.cards.firstOrNull(), onCancel = cancelFor)
        }
    }

    cancelAsk?.let { card ->
        ReasonDialog(
            title = "¿Anular este registro?",
            message = "${cardTitle(card)} perderá los ${card.points ?: 0} puntos de este registro. " +
                "Los puestos de los demás no cambian, y no se podrá volver a registrar en esta actividad.",
            confirm = "Anular",
            suggestions = CancelReasons,
            onConfirm = { reason ->
                cancelAsk = null
                controller.cancelCard(card, reason)
            },
            onDismiss = { cancelAsk = null },
        )
    }
}

private const val MAX_DIGITS = 6
private const val NOT_FOUND_AFTER_MS = 600L
private val LastResultHeight = 64.dp
private val DisplayHeight = 88.dp
private val NameHeight = 52.dp
private val RegisterHeight = 64.dp
private val Gap = 8.dp
private val Keys = listOf(
    listOf("1", "2", "3"),
    listOf("4", "5", "6"),
    listOf("7", "8", "9"),
    listOf(CLEAR, "0", BACKSPACE),
)
private const val CLEAR = "Borrar"
private const val BACKSPACE = "⌫"

/**
 * Shows number keypad.
 * typed "17" -> Ana found, record button
 */
@Composable
private fun TypedEntry(controller: Controller, latest: ScanCard?, onCancel: (ScanCard) -> (() -> Unit)?) {
    var text by remember { mutableStateOf("") }
    // The last lookup's answer, with the number it answers for: null while
    // a lookup for what is on screen has not come back yet.
    var lookup by remember { mutableStateOf<Pair<Int, NumberView?>?>(null) }
    // True once the number has stopped changing for a moment.
    var settled by remember { mutableStateOf(false) }
    val haptics = LocalHapticFeedback.current
    LaunchedEffect(text) {
        settled = false
        val n = text.toIntOrNull() ?: return@LaunchedEffect
        lookup = n to controller.findNumber(n)
        delay(NOT_FOUND_AFTER_MS)
        settled = true
    }

    val current = lookup?.takeIf { it.first == text.toIntOrNull() }
    val ready = current?.second
    // "Nobody has this number" waits for the answer and for typing to pause:
    // on the way to 123, numbers 1 and 12 may not exist, and must not flash red.
    val missing = current != null && current.second == null && settled

    /**
     * Handles key press.
     * "7" -> "17", "⌫" -> "1"
     */
    fun press(key: String) {
        haptics.performHapticFeedback(HapticFeedbackType.VirtualKey)
        text = when (key) {
            CLEAR -> ""
            BACKSPACE -> text.dropLast(1)
            "0" -> if (text.isEmpty()) text else (text + key).take(MAX_DIGITS) // no leading zeros
            else -> (text + key).take(MAX_DIGITS)
        }
    }

    // Keys share whatever height is left, within limits, so the Registrar
    // button stays on screen from small phones to large ones.
    BoxWithConstraints(Modifier.fillMaxSize().padding(horizontal = 12.dp).padding(bottom = 12.dp)) {
        val fixed = LastResultHeight + DisplayHeight + NameHeight + RegisterHeight + Gap * 7
        val keyHeight = ((maxHeight - fixed) / 4).coerceIn(44.dp, 76.dp)

        Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(Gap, Alignment.Bottom)) {
            LastResult(latest, onCancel = latest?.let(onCancel))

            Box(
                Modifier
                    .fillMaxWidth()
                    .height(DisplayHeight)
                    .border(2.dp, if (ready != null) Accent else Muted, RoundedCornerShape(12.dp)),
                contentAlignment = Alignment.Center,
            ) {
                if (text.isEmpty()) {
                    Text("Número de la camiseta", fontSize = 22.sp, color = Muted)
                } else {
                    Text(text, fontSize = 60.sp, fontWeight = FontWeight.Bold, letterSpacing = 4.sp, maxLines = 1)
                }
            }

            Box(Modifier.fillMaxWidth().height(NameHeight), contentAlignment = Alignment.Center) {
                Text(
                    when {
                        text.isEmpty() -> "Si el chip o el código QR no se pueden leer, marque el número."
                        missing -> "Nadie tiene el número $text en este teléfono."
                        ready == null -> "" // still looking, or still typing
                        !ready.active -> "${ready.name} (inactivo)"
                        else -> ready.name
                    },
                    fontSize = if (ready != null) 22.sp else 15.sp,
                    fontWeight = if (ready != null) FontWeight.SemiBold else FontWeight.Normal,
                    color = if (ready != null || text.isEmpty()) MaterialTheme.colorScheme.onSurface else Bad,
                    textAlign = TextAlign.Center,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            Column(verticalArrangement = Arrangement.spacedBy(Gap)) {
                Keys.forEach { row ->
                    Row(horizontalArrangement = Arrangement.spacedBy(Gap)) {
                        row.forEach { key ->
                            Button(
                                onClick = { press(key) },
                                shape = RoundedCornerShape(12.dp),
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = MaterialTheme.colorScheme.surfaceVariant,
                                    contentColor = MaterialTheme.colorScheme.onSurface,
                                ),
                                contentPadding = PaddingValues(0.dp),
                                modifier = Modifier.weight(1f).height(keyHeight),
                            ) {
                                Text(key, fontSize = if (key.length == 1) 30.sp else 18.sp, fontWeight = FontWeight.SemiBold)
                            }
                        }
                    }
                }
            }

            Button(
                enabled = ready != null,
                onClick = {
                    ready?.let {
                        haptics.performHapticFeedback(HapticFeedbackType.Confirm)
                        controller.recordTyped(it)
                        text = ""
                    }
                },
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier.fillMaxWidth().height(RegisterHeight),
            ) { Text("Registrar", fontSize = 24.sp, fontWeight = FontWeight.Bold) }
        }
    }
}

/**
 * Shows latest result.
 * ScanCard(Ana, OK) -> big result card
 */
@Composable
private fun LastResult(card: ScanCard?, onCancel: (() -> Unit)? = null) {
    val color = card?.let { cardLabel(it).second } ?: Muted
    Row(
        Modifier
            .fillMaxWidth()
            .height(LastResultHeight)
            .border(1.5.dp, color, RoundedCornerShape(12.dp))
            .padding(start = 12.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (card == null) {
            Text("Aquí aparece el último registro", color = Muted)
            return@Row
        }
        Column(Modifier.weight(1f)) {
            Text(
                cardTitle(card),
                fontSize = 17.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val (label, _) = cardLabel(card)
            val detail = if (card.status == CardStatus.OK && card.total != null) {
                label + " · total ${card.total}" + (card.position?.let { " · puesto $it" } ?: "")
            } else {
                label
            }
            Text(detail, color = color, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        onCancel?.let { TextButton(onClick = it) { Text("Anular") } }
    }
}

/**
 * Builds card title.
 * ScanCard(name = "Ana", number = 17) -> "#17 Ana"
 */
private fun cardTitle(card: ScanCard): String =
    listOfNotNull(card.number?.let { "#$it" }, card.name).joinToString(" ").ifEmpty { "Participante" }

/**
 * Labels card status.
 * OK with 10 points -> ("+10 puntos", Ok)
 */
private fun cardLabel(card: ScanCard): Pair<String, Color> = when (card.status) {
    CardStatus.SENDING -> "Enviando…" to Warn
    CardStatus.OK -> (card.points?.let { "+$it puntos" } ?: "Registrado") to Ok
    CardStatus.DUPLICATE, CardStatus.LOCAL_DUPLICATE -> "Ya registrado en esta actividad" to Bad
    CardStatus.UNKNOWN_CODE -> "Participante desconocido" to Bad
    CardStatus.NO_ACTIVITY -> "No había actividad en curso" to Bad
    CardStatus.BAD_TAG -> "No se pudo leer" to Bad
    CardStatus.CANCELLED -> "Anulado · se quitaron ${card.points ?: 0} puntos" to Muted
}

/**
 * Draws result card.
 * ScanCard(Ana, OK) -> green card "Ana +10"
 */
@Composable
private fun ResultCard(card: ScanCard, onCancel: (() -> Unit)? = null) {
    val (label, color) = cardLabel(card)
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f).padding(14.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    cardTitle(card),
                    fontWeight = FontWeight.SemiBold,
                    fontSize = 18.sp,
                )
                Text(label, color = color, fontWeight = FontWeight.SemiBold)
                if (card.status == CardStatus.OK && card.total != null) {
                    val place = card.position?.let { " · puesto $it" } ?: ""
                    Text("Tenía ${card.previous ?: 0} · ahora ${card.total}$place")
                }
            }
            onCancel?.let { TextButton(onClick = it, modifier = Modifier.padding(end = 4.dp)) { Text("Anular") } }
        }
    }
}

// -------------------------------------------------------------- team results

/** A result waiting for confirmation. */
private data class Pending(val team: TeamCardView, val position: Int?, val points: Int)

/**
 * Shows team pane.
 * TeamBoardView -> team list with positions
 */
@Composable
@OptIn(ExperimentalLayoutApi::class)
private fun TeamPane(board: TeamBoardView?, busy: Boolean, controller: Controller) {
    var confirm by remember { mutableStateOf<Pending?>(null) }
    var typing by remember { mutableStateOf<TeamCardView?>(null) }

    if (board == null) {
        Text("Cargando equipos…", Modifier.padding(16.dp))
        return
    }
    if (board.teams.isEmpty()) {
        Text("No tiene equipos asignados en esta etapa.", Modifier.padding(16.dp))
        return
    }

    // Who already holds each place, shown in the points table at the top.
    val holders = board.teams
        .mapNotNull { t -> t.award?.position?.let { it to t.name } }
        .groupBy({ it.first }, { it.second })
    val awarded = board.teams.count { it.award != null }

    LazyColumn(
        Modifier.fillMaxSize().padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        // The explanation and the points table once, instead of on every team.
        item(key = "legend") {
            Card(
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("Toque el puesto en que quedó cada equipo. Cada integrante recibe los puntos de ese puesto.")
                    Text("PUNTOS POR PUESTO", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = Muted)
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        board.ladder.forEach { step ->
                            val holder = holders[step.position]
                            Text(
                                "${step.position}.º  ${step.points} pts" + (holder?.let { " · ${it.joinToString()}" } ?: ""),
                                fontSize = 14.sp,
                                color = if (holder != null) Ok else MaterialTheme.colorScheme.onSurface,
                                modifier = Modifier
                                    .border(1.dp, if (holder != null) Ok else Muted, RoundedCornerShape(50))
                                    .padding(horizontal = 10.dp, vertical = 4.dp),
                            )
                        }
                    }
                    Text("$awarded de ${board.teams.size} equipos con resultado", fontSize = 13.sp, color = Muted)
                }
            }
        }
        items(board.teams, key = { it.teamId }) { team ->
            Card(
                colors = CardDefaults.cardColors(
                    containerColor = if (team.award != null) Color(0xFF1E3326) else MaterialTheme.colorScheme.surface,
                ),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("Equipo ${team.name}", fontWeight = FontWeight.SemiBold, fontSize = 18.sp, modifier = Modifier.weight(1f))
                        Text("${team.members} integrantes", fontSize = 13.sp, color = Muted)
                    }
                    val award = team.award
                    if (award != null) {
                        val place = award.position?.let { "$it.º puesto · " } ?: ""
                        Text("✓ $place${award.points} puntos a cada uno", color = Ok, fontWeight = FontWeight.SemiBold)
                        Text("Registrado por ${award.by}", fontSize = 13.sp, color = Muted)
                    } else {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            board.ladder.forEach { step ->
                                // Ties are allowed, so a held place stays tappable, only quieter.
                                OutlinedButton(
                                    onClick = { confirm = Pending(team, step.position, step.points) },
                                    modifier = Modifier.alpha(if (holders.containsKey(step.position)) 0.6f else 1f),
                                ) { Text("${step.position}.º", fontSize = 18.sp, fontWeight = FontWeight.SemiBold) }
                            }
                            TextButton(onClick = { typing = team }) { Text("Otro valor") }
                        }
                    }
                }
            }
        }
    }

    typing?.let { team ->
        var text by remember(team.teamId) { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { typing = null },
            title = { Text("Puntos para ${team.name}") },
            text = {
                OutlinedTextField(
                    value = text,
                    onValueChange = { v -> text = v.filter(Char::isDigit).take(5) },
                    label = { Text("Puntos por integrante") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    singleLine = true,
                )
            },
            confirmButton = {
                Button(enabled = text.isNotEmpty(), onClick = {
                    confirm = Pending(team, null, text.toInt())
                    typing = null
                }) { Text("Siguiente") }
            },
            dismissButton = { TextButton(onClick = { typing = null }) { Text("Cancelar") } },
        )
    }

    confirm?.let { p ->
        AlertDialog(
            onDismissRequest = { confirm = null },
            title = { Text("¿Confirmar resultado?") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        "Equipo ${p.team.name}" + (p.position?.let { ": $it.º puesto" } ?: ""),
                        fontSize = 20.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text("${p.points} puntos para cada uno de sus ${p.team.members} integrantes.", fontSize = 16.sp)
                }
            },
            confirmButton = {
                Button(enabled = !busy, onClick = {
                    if (p.position != null) {
                        controller.award(p.team, p.position, null)
                    } else {
                        controller.award(p.team, null, p.points)
                    }
                    confirm = null
                }) { Text("Confirmar") }
            },
            dismissButton = { TextButton(onClick = { confirm = null }) { Text("Cancelar") } },
        )
    }
}
