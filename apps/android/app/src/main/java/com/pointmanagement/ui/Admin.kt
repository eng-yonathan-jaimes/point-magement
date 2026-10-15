package com.pointmanagement.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.pointmanagement.data.Controller
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch
import uniffi.pm_ffi.ChurchView
import uniffi.pm_ffi.ContestKindView
import uniffi.pm_ffi.ControlOutcome
import uniffi.pm_ffi.EntrySourceView
import uniffi.pm_ffi.LeaderboardView
import uniffi.pm_ffi.ParticipantView
import uniffi.pm_ffi.PointEntryView
import uniffi.pm_ffi.PointHistoryView
import uniffi.pm_ffi.ProgramItemView
import uniffi.pm_ffi.ProgramStageView
import uniffi.pm_ffi.RunStateView
import uniffi.pm_ffi.newRequestId
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

// Admin screens: the same options as the web panel, laid out for a phone.
// Each one loads when shown and again whenever the server announces a
// change to what it displays, so nobody has to refresh by hand.

private val Line = Color(0xFF2B313D)

/**
 * Reloads on change.
 * (controller, {"churches"}) -> reload() on "churches"
 */
@Composable
internal fun ReloadOn(controller: Controller, topics: Set<String>, key: Any? = Unit, reload: suspend () -> Unit) {
    val latest by rememberUpdatedState(reload)
    LaunchedEffect(key) {
        latest()
        controller.changes.filter { it == "all" || it in topics }.conflate().collect { latest() }
    }
}

/**
 * Shows error text.
 * "Sin conexión" -> red text, null -> nothing
 */
@Composable
private fun ErrorText(error: String?) {
    if (error != null) Text(error, color = Bad, modifier = Modifier.padding(vertical = 4.dp))
}

private val timeFormat = SimpleDateFormat("h:mm a", Locale.forLanguageTag("es-CO"))

/**
 * Formats clock time.
 * 1700000000000 -> "3:42 p. m."
 */
internal fun clock(ms: Long?): String = ms?.let { timeFormat.format(Date(it)) } ?: ""

/**
 * Describes elapsed time.
 * 12 minutes ago -> "hace 12 min"
 */
private fun elapsed(since: Long?, now: Long): String {
    if (since == null) return ""
    val mins = ((now - since) / 60_000).coerceAtLeast(0)
    return when {
        mins < 1 -> "hace un momento"
        mins < 60 -> "hace $mins min"
        else -> "hace ${mins / 60} h ${mins % 60} min"
    }
}

/**
 * Labels contest kind.
 * TEAM -> "Resultado por equipos"
 */
private fun kindLabel(kind: ContestKindView) = when (kind) {
    ContestKindView.RANKED_SCAN -> "Escaneo por orden de llegada"
    ContestKindView.FIXED_SCAN -> "Escaneo con puntos fijos"
    ContestKindView.TEAM -> "Resultado por equipos"
}

/**
 * Words control outcome.
 * OTHER_RUNNING -> "Primero termine la actividad en curso"
 */
private fun controlMessage(outcome: ControlOutcome) = when (outcome) {
    ControlOutcome.OK -> null
    ControlOutcome.ALREADY_RUNNING -> "Esa actividad ya está en curso"
    ControlOutcome.ALREADY_ENDED -> "Esa actividad ya terminó"
    ControlOutcome.OTHER_RUNNING -> "Primero termine la actividad en curso"
    ControlOutcome.NOT_RUNNING -> "Esa actividad no está en curso"
}

// ------------------------------------------------------------------ en vivo

/** Starting or ending an activity, waiting for confirmation. */
private data class Control(val item: ProgramItemView, val start: Boolean)

/**
 * Shows live program.
 * program -> running card, next card, timeline
 */
@Composable
fun LiveScreen(controller: Controller, canControl: Boolean) {
    val admin = controller.admin
    val scope = rememberCoroutineScope()
    var program by remember { mutableStateOf<List<ProgramStageView>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var ask by remember { mutableStateOf<Control?>(null) }
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }

    LaunchedEffect(Unit) {
        while (true) {
            delay(30_000)
            now = System.currentTimeMillis()
        }
    }
    ReloadOn(controller, setOf("schedule", "activity")) {
        error = admin.attempt { program = admin.program() }
    }

    val all = program.orEmpty().flatMap { s -> s.items.map { s.name to it } }
    val running = all.firstOrNull { it.second.state == RunStateView.RUNNING }
    val next = all.firstOrNull { it.second.state == RunStateView.PENDING }
    val done = all.count { it.second.state == RunStateView.ENDED }

    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        item { ErrorText(error) }
        item {
            HeroCard(label = "Ahora", highlight = running != null) {
                if (running == null) {
                    Text("Nada en curso", fontSize = 20.sp, color = Muted)
                } else {
                    val (stage, item) = running
                    Text(item.name, fontSize = 22.sp, fontWeight = FontWeight.Bold)
                    Text("$stage · ${kindLabel(item.kind)}", color = Muted)
                    Text("Empezó a las ${clock(item.startedAtMs)} · ${elapsed(item.startedAtMs, now)}", fontSize = 13.sp, color = Muted)
                    if (canControl) {
                        Button(
                            onClick = { ask = Control(item, start = false) },
                            enabled = !busy,
                            colors = ButtonDefaults.buttonColors(containerColor = Bad),
                            modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                        ) { Text("Terminar ahora", color = Color.White) }
                    }
                }
            }
        }
        item {
            HeroCard(label = "Siguiente", highlight = false) {
                if (next == null) {
                    Text(if (all.isEmpty()) "Sin actividades" else "No quedan actividades", fontSize = 20.sp, color = Muted)
                } else {
                    val (stage, item) = next
                    Text(item.name, fontSize = 20.sp, fontWeight = FontWeight.Bold)
                    Text("$stage · ${kindLabel(item.kind)}", color = Muted)
                    item.plannedStartMs?.let { Text("Prevista para las ${clock(it)}", fontSize = 13.sp, color = Muted) }
                    if (canControl) {
                        if (running != null) {
                            Text("Termine primero la actividad en curso.", fontSize = 13.sp, color = Muted)
                        } else {
                            Button(
                                onClick = { ask = Control(item, start = true) },
                                enabled = !busy,
                                modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                            ) { Text("Iniciar ahora") }
                        }
                    }
                }
            }
        }
        if (all.isNotEmpty()) {
            item {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    LinearProgressIndicator(
                        progress = { done.toFloat() / all.size },
                        color = Ok,
                        trackColor = Line,
                        modifier = Modifier.fillMaxWidth().height(8.dp),
                    )
                    Text("$done de ${all.size} actividades terminadas", fontSize = 13.sp, color = Muted)
                }
            }
        }
        program.orEmpty().forEachIndexed { i, stage ->
            item(key = "stage-$i") {
                val ended = stage.items.count { it.state == RunStateView.ENDED }
                Row(Modifier.fillMaxWidth().padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(stage.name.uppercase(), fontWeight = FontWeight.Bold, fontSize = 13.sp, modifier = Modifier.weight(1f))
                    Text(
                        if (stage.items.isNotEmpty() && ended == stage.items.size) "Terminada" else "$ended de ${stage.items.size}",
                        fontSize = 13.sp,
                        color = Muted,
                    )
                }
            }
            items(stage.items, key = { it.activityId }) { item ->
                TimelineRow(
                    item = item,
                    isNext = item.activityId == next?.second?.activityId,
                    now = now,
                    canStart = canControl && running == null && item.state == RunStateView.PENDING && !busy,
                    onStart = { ask = Control(item, start = true) },
                )
            }
        }
        if (program?.isEmpty() == true) {
            item { Text("Todavía no hay etapas. Créelas en el panel de administración.", color = Muted) }
        }
    }

    ask?.let { a ->
        AlertDialog(
            onDismissRequest = { ask = null },
            title = { Text(if (a.start) "¿Iniciar ahora?" else "¿Terminar ahora?") },
            text = {
                Text(
                    a.item.name + if (a.start) "" else "\n\nLos escaneos posteriores no contarán.",
                    fontSize = 18.sp,
                )
            },
            confirmButton = {
                Button(enabled = !busy, onClick = {
                    ask = null
                    scope.launch {
                        busy = true
                        // The server can refuse, e.g. when another activity started meanwhile.
                        var refused: String? = null
                        error = admin.attempt {
                            val r = if (a.start) admin.start(a.item.activityId) else admin.end(a.item.activityId)
                            refused = controlMessage(r.outcome)
                            program = admin.program()
                        } ?: refused
                        busy = false
                    }
                }) { Text(if (a.start) "Iniciar" else "Terminar") }
            },
            dismissButton = { TextButton(onClick = { ask = null }) { Text("Cancelar") } },
        )
    }
}

/**
 * Draws highlight card.
 * ("En curso", true) -> filled card
 */
@Composable
private fun HeroCard(label: String, highlight: Boolean, content: @Composable () -> Unit) {
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
        border = BorderStroke(1.dp, if (highlight) Accent else Line),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(
                label.uppercase(),
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold,
                color = if (highlight) Accent else Muted,
            )
            content()
        }
    }
}

/**
 * Draws timeline row.
 * Relay pending 15:00 -> "3:00 p. m. Relay [Iniciar]"
 */
@Composable
private fun TimelineRow(item: ProgramItemView, isNext: Boolean, now: Long, canStart: Boolean, onStart: () -> Unit) {
    val ended = item.state == RunStateView.ENDED
    val running = item.state == RunStateView.RUNNING
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Top) {
        Text(
            clock(if (item.state == RunStateView.PENDING) item.plannedStartMs else item.startedAtMs),
            fontSize = 12.sp,
            color = Muted,
            modifier = Modifier.width(60.dp).padding(top = 2.dp),
        )
        val dot = Modifier.padding(top = 3.dp, end = 12.dp).size(16.dp)
        Box(
            when {
                ended -> dot.background(Ok, CircleShape)
                running -> dot.background(Accent, CircleShape)
                else -> dot.border(2.dp, if (isNext) Accent else Muted, CircleShape)
            },
            contentAlignment = Alignment.Center,
        ) {
            if (ended) Text("✓", fontSize = 10.sp, fontWeight = FontWeight.Bold, color = Color(0xFF12141A))
        }
        Column(Modifier.weight(1f).padding(bottom = 12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    item.name,
                    fontWeight = if (ended) FontWeight.Normal else FontWeight.SemiBold,
                    color = if (ended) Muted else MaterialTheme.colorScheme.onSurface,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (running) Tag("En curso", filled = true)
                if (isNext) Tag("Siguiente", filled = false)
            }
            Text(
                kindLabel(item.kind) + when {
                    ended -> " · terminó a las ${clock(item.endedAtMs)}"
                    running -> " · ${elapsed(item.startedAtMs, now)}"
                    else -> ""
                },
                fontSize = 12.sp,
                color = Muted,
            )
        }
        if (canStart) {
            OutlinedButton(onClick = onStart, contentPadding = PaddingValues(horizontal = 12.dp)) { Text("Iniciar") }
        }
    }
}

/**
 * Draws small tag.
 * ("En curso", true) -> filled pill
 */
@Composable
private fun Tag(text: String, filled: Boolean) {
    Text(
        text.uppercase(),
        fontSize = 10.sp,
        fontWeight = FontWeight.Bold,
        color = if (filled) Color(0xFF12141A) else Accent,
        modifier = Modifier
            .then(if (filled) Modifier.background(Accent, RoundedCornerShape(50)) else Modifier.border(1.dp, Accent, RoundedCornerShape(50)))
            .padding(horizontal = 8.dp, vertical = 1.dp),
    )
}

// -------------------------------------------------------------------- tabla

/**
 * Shows the leaderboard.
 * rows -> "1. Ana P. 120"
 */
@Composable
fun BoardScreen(controller: Controller) {
    val admin = controller.admin
    var search by remember { mutableStateOf("") }
    var board by remember { mutableStateOf<LeaderboardView?>(null) }
    var error by remember { mutableStateOf<String?>(null) }

    ReloadOn(controller, setOf("scores"), key = search) {
        if (search.isNotEmpty()) delay(300) // wait for the typing to settle
        error = admin.attempt { board = admin.leaderboard(search) }
    }

    Column(Modifier.fillMaxSize().padding(horizontal = 12.dp)) {
        OutlinedTextField(
            value = search,
            onValueChange = { search = it.take(40) },
            label = { Text("Buscar por número o nombre") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth().padding(vertical = 8.dp),
        )
        ErrorText(error)
        board?.let { b -> Text("${b.participants} participantes", fontSize = 13.sp, color = Muted) }
        LazyColumn(verticalArrangement = Arrangement.spacedBy(2.dp), contentPadding = PaddingValues(vertical = 8.dp)) {
            items(board?.rows.orEmpty(), key = { it.number }) { row ->
                Row(
                    Modifier.fillMaxWidth().padding(vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        "${row.rank}",
                        fontWeight = FontWeight.Bold,
                        fontSize = 18.sp,
                        color = if (row.rank <= 3) Accent else MaterialTheme.colorScheme.onSurface,
                        modifier = Modifier.width(44.dp),
                    )
                    Text("#${row.number}", color = Muted, modifier = Modifier.width(56.dp))
                    Text(row.name, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text("${row.total}", fontWeight = FontWeight.Bold, fontSize = 18.sp)
                }
            }
        }
    }
}

// ------------------------------------------------------------ participantes

/** The participant form: [person] null means a new one. */
private data class Editing(val person: ParticipantView?)

/**
 * Shows participant list.
 * participants -> searchable list with edit
 */
@Composable
fun PeopleScreen(controller: Controller, canRegister: Boolean, canManual: Boolean) {
    val admin = controller.admin
    // The participant whose points screen is open.
    var pointsOf by remember { mutableStateOf<ParticipantView?>(null) }
    var people by remember { mutableStateOf<List<ParticipantView>?>(null) }
    var churches by remember { mutableStateOf<List<ChurchView>>(emptyList()) }
    var search by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var editing by remember { mutableStateOf<Editing?>(null) }

    pointsOf?.let { p ->
        PointsScreen(controller, p, canChange = canManual, onBack = { pointsOf = null })
        return
    }

    // Totals are on this list, so scans and team results change it too.
    ReloadOn(controller, setOf("participants", "churches", "scores")) {
        error = admin.attempt {
            people = admin.participants()
            churches = admin.churches()
        }
    }

    val q = search.trim().lowercase()
    val shown = people.orEmpty().filter { p ->
        q.isEmpty() || p.number.toString().startsWith(q) || "${p.firstName} ${p.lastName}".lowercase().contains(q)
    }
    val churchName = churches.associate { it.id to it.name }

    Column(Modifier.fillMaxSize().padding(horizontal = 12.dp)) {
        Row(Modifier.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = search,
                onValueChange = { search = it.take(40) },
                label = { Text("Buscar") },
                singleLine = true,
                modifier = Modifier.weight(1f),
            )
            if (canRegister) {
                Spacer(Modifier.width(8.dp))
                Button(onClick = { editing = Editing(null) }) { Text("Nuevo") }
            }
        }
        if (canRegister) {
            OutlinedButton(onClick = controller::openWriteChip, modifier = Modifier.fillMaxWidth()) {
                Text("Grabar chip de camiseta")
            }
        }
        ErrorText(error)
        people?.let { Text("${shown.size} de ${it.size} participantes", fontSize = 13.sp, color = Muted, modifier = Modifier.padding(top = 6.dp)) }
        LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp), contentPadding = PaddingValues(vertical = 8.dp)) {
            items(shown, key = { it.id }) { p ->
                Card(
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                    modifier = Modifier.fillMaxWidth().clickable { if (canRegister) editing = Editing(p) else pointsOf = p },
                ) {
                    Row(Modifier.padding(14.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(
                                "#${p.number} ${p.firstName} ${p.lastName}",
                                fontWeight = FontWeight.SemiBold,
                                color = if (p.active) MaterialTheme.colorScheme.onSurface else Muted,
                            )
                            val details = listOfNotNull(
                                p.churchId?.let { churchName[it] },
                                p.age?.let { "$it años" },
                                if (p.active) null else "inactivo",
                            )
                            if (details.isNotEmpty()) Text(details.joinToString(" · "), fontSize = 13.sp, color = Muted)
                        }
                        Text("${p.total}", fontWeight = FontWeight.Bold, fontSize = 18.sp)
                    }
                }
            }
        }
    }

    editing?.let { e ->
        ParticipantDialog(
            controller = controller,
            person = e.person,
            churches = churches,
            onDone = { editing = null },
            onPoints = e.person?.let { p -> { editing = null; pointsOf = p } },
        )
    }
}

/**
 * Edits a participant.
 * ParticipantView(17) -> dialog with fields
 */
@Composable
private fun ParticipantDialog(
    controller: Controller,
    person: ParticipantView?,
    churches: List<ChurchView>,
    onDone: () -> Unit,
    onPoints: (() -> Unit)?,
) {
    val admin = controller.admin
    val scope = rememberCoroutineScope()
    var number by remember { mutableStateOf(person?.number?.toString() ?: "") }
    var first by remember { mutableStateOf(person?.firstName ?: "") }
    var last by remember { mutableStateOf(person?.lastName ?: "") }
    var age by remember { mutableStateOf(person?.age?.toString() ?: "") }
    var churchId by remember { mutableStateOf(person?.churchId) }
    var active by remember { mutableStateOf(person?.active ?: true) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    AlertDialog(
        onDismissRequest = onDone,
        title = { Text(if (person == null) "Nuevo participante" else "Participante #${person.number}") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = number,
                    onValueChange = { number = it.filter(Char::isDigit).take(6) },
                    label = { Text(if (person == null) "Número (vacío: el siguiente libre)" else "Número") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                )
                OutlinedTextField(value = first, onValueChange = { first = it.take(60) }, label = { Text("Nombre") }, singleLine = true)
                OutlinedTextField(value = last, onValueChange = { last = it.take(60) }, label = { Text("Apellido") }, singleLine = true)
                OutlinedTextField(
                    value = age,
                    onValueChange = { age = it.filter(Char::isDigit).take(3) },
                    label = { Text("Edad") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                )
                ChurchPicker(churches, churchId) { churchId = it }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("Activo", modifier = Modifier.weight(1f))
                    Switch(checked = active, onCheckedChange = { active = it })
                }
                if (person != null) {
                    onPoints?.let { TextButton(onClick = it) { Text("Puntos e historial") } }
                    TextButton(onClick = {
                        onDone()
                        controller.loadTag(person.number)
                    }) { Text("Grabar el chip de esta camiseta") }
                }
                ErrorText(error)
            }
        },
        confirmButton = {
            Button(
                enabled = !busy && first.isNotBlank() && last.isNotBlank(),
                onClick = {
                    scope.launch {
                        busy = true
                        error = admin.attempt {
                            admin.saveParticipant(
                                id = person?.id,
                                number = number.toIntOrNull(),
                                firstName = first,
                                lastName = last,
                                age = age.toIntOrNull(),
                                churchId = churchId,
                                active = active,
                            )
                        }
                        busy = false
                        if (error == null) onDone()
                    }
                },
            ) { Text(if (busy) "Guardando…" else "Guardar") }
        },
        dismissButton = { TextButton(onClick = onDone) { Text("Cancelar") } },
    )
}

/**
 * Picks a church.
 * [Central, North] -> dropdown, onPick(5)
 */
@Composable
private fun ChurchPicker(churches: List<ChurchView>, selected: Int?, onPick: (Int?) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        OutlinedButton(onClick = { open = true }, modifier = Modifier.fillMaxWidth()) {
            Text(
                "Iglesia: " + (churches.firstOrNull { it.id == selected }?.name ?: "ninguna"),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            DropdownMenuItem(text = { Text("Ninguna") }, onClick = { onPick(null); open = false })
            churches.forEach { c ->
                DropdownMenuItem(text = { Text(c.name) }, onClick = { onPick(c.id); open = false })
            }
        }
    }
}

// ----------------------------------------------------------------- iglesias

/**
 * Shows church list.
 * churches -> list with add/edit
 */
@Composable
fun ChurchesScreen(controller: Controller) {
    val admin = controller.admin
    var churches by remember { mutableStateOf<List<ChurchView>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var editing by remember { mutableStateOf<ChurchView?>(null) }
    var creating by remember { mutableStateOf(false) }

    ReloadOn(controller, setOf("churches")) {
        error = admin.attempt { churches = admin.churches() }
    }

    Column(Modifier.fillMaxSize().padding(horizontal = 12.dp)) {
        Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(churches?.let { "${it.size} iglesias" } ?: "", color = Muted, modifier = Modifier.weight(1f))
            Button(onClick = { creating = true }) { Text("Nueva iglesia") }
        }
        ErrorText(error)
        LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp), contentPadding = PaddingValues(vertical = 8.dp)) {
            items(churches.orEmpty(), key = { it.id }) { c ->
                Card(
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                    modifier = Modifier.fillMaxWidth().clickable { editing = c },
                ) {
                    Column(Modifier.padding(14.dp)) {
                        Text(c.name, fontWeight = FontWeight.SemiBold)
                        c.address?.let { Text(it, fontSize = 13.sp, color = Muted) }
                    }
                }
            }
        }
    }

    if (creating || editing != null) {
        ChurchDialog(controller, editing) {
            creating = false
            editing = null
        }
    }
}

/**
 * Edits a church.
 * ChurchView("Central") -> dialog, saved
 */
@Composable
private fun ChurchDialog(controller: Controller, church: ChurchView?, onDone: () -> Unit) {
    val admin = controller.admin
    val scope = rememberCoroutineScope()
    var name by remember { mutableStateOf(church?.name ?: "") }
    var address by remember { mutableStateOf(church?.address ?: "") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    AlertDialog(
        onDismissRequest = onDone,
        title = { Text(if (church == null) "Nueva iglesia" else "Editar iglesia") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(value = name, onValueChange = { name = it.take(80) }, label = { Text("Nombre") }, singleLine = true)
                OutlinedTextField(value = address, onValueChange = { address = it.take(120) }, label = { Text("Dirección (opcional)") }, singleLine = true)
                ErrorText(error)
            }
        },
        confirmButton = {
            Button(enabled = !busy && name.isNotBlank(), onClick = {
                scope.launch {
                    busy = true
                    error = admin.attempt { admin.saveChurch(church?.id, name, address) }
                    busy = false
                    if (error == null) onDone()
                }
            }) { Text(if (busy) "Guardando…" else "Guardar") }
        },
        dismissButton = { TextButton(onClick = onDone) { Text("Cancelar") } },
    )
}

// ------------------------------------------------------------ puntos a mano

/** Common reasons for cancelling a scan, one tap each. */
internal val CancelReasons = listOf("Camiseta equivocada", "Escaneo por error", "Actividad equivocada")

/**
 * Asks why before something that takes points away; the reason is kept in
 * the ledger. Common reasons are one tap, and anything can be typed.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ReasonDialog(
    title: String,
    message: String,
    confirm: String,
    suggestions: List<String>,
    onConfirm: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    var reason by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(message)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    suggestions.forEach { s -> SuggestionChip(onClick = { reason = s }, label = { Text(s) }) }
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
            ) { Text(confirm, color = Color.White) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Volver") } },
    )
}

private val dateTimeFormat = SimpleDateFormat("EEE d MMM, h:mm a", Locale.forLanguageTag("es-CO"))

private fun sourceLabel(source: EntrySourceView) = when (source) {
    EntrySourceView.NFC -> "Chip"
    EntrySourceView.QR -> "Código QR"
    EntrySourceView.TYPED -> "Número escrito"
    EntrySourceView.MANUAL -> "A mano"
    EntrySourceView.SYSTEM -> "Reclasificación automática"
}

/**
 * One participant's points on the phone: the total, adding or removing by
 * hand with a reason [decision 4], and the ledger, from which a mistaken
 * scan can be cancelled [decision 20]. Reloads live, like every screen.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PointsScreen(controller: Controller, person: ParticipantView, canChange: Boolean, onBack: () -> Unit) {
    val admin = controller.admin
    val scope = rememberCoroutineScope()
    var history by remember { mutableStateOf<PointHistoryView?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var adding by remember { mutableStateOf(true) }
    var amount by remember { mutableStateOf("") }
    var reason by remember { mutableStateOf("") }
    // Kept until a change succeeds, so a retry after a lost answer counts once.
    var requestId by remember { mutableStateOf(newRequestId()) }
    var cancelling by remember { mutableStateOf<PointEntryView?>(null) }

    BackHandler(onBack = onBack)
    ReloadOn(controller, setOf("scores", "participants"), key = person.id) {
        error = admin.attempt { history = admin.history(person.id) }
    }

    fun save() {
        val n = amount.toIntOrNull() ?: return
        scope.launch {
            busy = true
            message = null
            var done: String? = null
            error = admin.attempt {
                val r = admin.adjustPoints(person.id, requestId, if (adding) n else -n, reason)
                requestId = newRequestId()
                done = when {
                    adding -> "Se sumaron ${r.applied} puntos. Ahora tiene ${r.newTotal}."
                    r.applied == 0 -> "Ya tenía 0 puntos; no se quitó nada."
                    r.applied < r.requested -> "Tenía ${r.applied} puntos; se quitaron ${r.applied} y quedó en ${r.newTotal}."
                    else -> "Se quitaron ${r.applied} puntos. Ahora tiene ${r.newTotal}."
                }
                history = admin.history(person.id)
            }
            if (error == null) {
                message = done
                amount = ""
                reason = ""
            }
            busy = false
        }
    }

    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        item {
            Row(verticalAlignment = Alignment.CenterVertically) {
                TextButton(onClick = onBack) { Text("← Volver") }
                Spacer(Modifier.weight(1f))
                Text("${history?.total ?: person.total} puntos", fontSize = 26.sp, fontWeight = FontWeight.Bold, color = Accent)
            }
            Text("#${person.number} ${person.firstName} ${person.lastName}", fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
            ErrorText(error)
            message?.let { Text(it, color = Ok, fontWeight = FontWeight.SemiBold) }
        }

        if (canChange) {
            item {
                Card(
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text("SUMAR O RESTAR PUNTOS", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = Muted)
                        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                            SegmentedButton(
                                selected = adding,
                                onClick = { adding = true },
                                shape = SegmentedButtonDefaults.itemShape(0, 2),
                            ) { Text("Sumar") }
                            SegmentedButton(
                                selected = !adding,
                                onClick = { adding = false },
                                shape = SegmentedButtonDefaults.itemShape(1, 2),
                            ) { Text("Restar") }
                        }
                        OutlinedTextField(
                            value = amount,
                            onValueChange = { amount = it.filter(Char::isDigit).take(5) },
                            label = { Text("Puntos") },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                            modifier = Modifier.fillMaxWidth(),
                        )
                        OutlinedTextField(
                            value = reason,
                            onValueChange = { reason = it.take(200) },
                            label = { Text("Motivo (obligatorio)") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        Button(
                            enabled = !busy && (amount.toIntOrNull() ?: 0) > 0 && reason.isNotBlank(),
                            onClick = ::save,
                            modifier = Modifier.fillMaxWidth(),
                        ) { Text(if (busy) "Guardando…" else if (adding) "Sumar puntos" else "Restar puntos") }
                    }
                }
            }
        }

        item { Text("HISTORIAL", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = Muted, modifier = Modifier.padding(top = 4.dp)) }
        items(history?.entries.orEmpty()) { e ->
            Card(
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(
                            e.activity ?: "Ajuste fuera de actividad",
                            fontWeight = FontWeight.SemiBold,
                            color = if (e.cancelled) Muted else MaterialTheme.colorScheme.onSurface,
                            textDecoration = if (e.cancelled) TextDecoration.LineThrough else null,
                        )
                        Text(
                            listOfNotNull(
                                sourceLabel(e.source),
                                e.position?.let { "$it.º puesto" },
                                if (e.cancelled) "anulado" else null,
                            ).joinToString(" · "),
                            fontSize = 12.sp,
                            color = Muted,
                        )
                        Text("${dateTimeFormat.format(Date(e.atMs))} · ${e.by}", fontSize = 12.sp, color = Muted)
                        e.reason?.let { Text(it, fontSize = 13.sp) }
                    }
                    Column(horizontalAlignment = Alignment.End) {
                        Text(
                            (if (e.delta > 0) "+" else "") + e.delta,
                            fontSize = 18.sp,
                            fontWeight = FontWeight.Bold,
                            color = if (e.cancelled) Muted else if (e.delta > 0) Ok else Bad,
                        )
                        e.requested?.let { Text("se pidieron $it", fontSize = 11.sp, color = Muted) }
                        Text("total ${e.totalAfter}", fontSize = 12.sp, color = Muted)
                        if (canChange && e.cancelScan != null) {
                            TextButton(onClick = { cancelling = e }) { Text("Anular") }
                        }
                    }
                }
            }
        }
        if (history?.entries?.isEmpty() == true) {
            item { Text("Todavía no tiene puntos.", color = Muted) }
        }
    }

    cancelling?.let { e ->
        ReasonDialog(
            title = "¿Anular este registro?",
            message = "Se quitarán los ${e.delta} puntos de ${e.activity ?: "la actividad"}. " +
                "Los puestos de los demás no cambian.",
            confirm = "Anular",
            suggestions = CancelReasons,
            onConfirm = { why ->
                cancelling = null
                scope.launch {
                    busy = true
                    message = null
                    var done: String? = null
                    error = admin.attempt {
                        val r = admin.cancelScan(e.cancelScan!!, why)
                        done = if (r.alreadyCancelled) {
                            "Ese registro ya estaba anulado."
                        } else {
                            "Registro anulado: se quitaron ${r.removed} puntos. Ahora tiene ${r.newTotal}."
                        }
                        history = admin.history(person.id)
                    }
                    if (error == null) message = done
                    busy = false
                }
            },
            onDismiss = { cancelling = null },
        )
    }
}
