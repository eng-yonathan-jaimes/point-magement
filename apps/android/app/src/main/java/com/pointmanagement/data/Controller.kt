package com.pointmanagement.data

import android.nfc.Tag
import android.os.Build
import android.os.SystemClock
import android.util.Base64
import com.pointmanagement.nfc.Tags
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.pm_ffi.ActivityScreen
import uniffi.pm_ffi.ActivityView
import uniffi.pm_ffi.AwardOutcome
import uniffi.pm_ffi.BatchOutcome
import uniffi.pm_ffi.FfiException
import uniffi.pm_ffi.MeView
import uniffi.pm_ffi.NumberView
import uniffi.pm_ffi.PermissionView
import uniffi.pm_ffi.ScanOutcome
import uniffi.pm_ffi.ScanSource
import uniffi.pm_ffi.Scanner
import uniffi.pm_ffi.TeamBoardView
import uniffi.pm_ffi.TeamCardView
import uniffi.pm_ffi.decodeLogin
import uniffi.pm_ffi.decodeMe
import uniffi.pm_ffi.decodeTag
import uniffi.pm_ffi.decodeTeamAward
import uniffi.pm_ffi.decodeTeamBoard
import uniffi.pm_ffi.encodeLogin
import uniffi.pm_ffi.encodeTeamAward
import uniffi.pm_ffi.verifyAccessCode
import java.io.IOException
import java.util.UUID

enum class Phase { LOGGED_OUT, LOCKED, READY }

/** How the scan screen takes a participant: chip, camera or typed number. */
enum class Input { CHIP, QR, TYPED }

/** The sections of the home screen, in the bottom bar. */
enum class Tab { SCAN, LIVE, BOARD, PEOPLE, CHURCHES }

enum class CardStatus { SENDING, OK, DUPLICATE, LOCAL_DUPLICATE, UNKNOWN_CODE, NO_ACTIVITY, BAD_TAG, CANCELLED }

/** One result card on the scan screen. */
data class ScanCard(
    val id: String,
    val status: CardStatus,
    val name: String?,
    val number: Int?,
    val previous: Int? = null,
    val points: Int? = null,
    val total: Int? = null,
    val position: Int? = null,
)

data class Banner(val text: String, val isError: Boolean)

/** The "write chip" screen. */
data class WriteChip(
    val number: Int? = null,
    val name: String? = null,
    val payload: ByteArray? = null,
    val status: String = "Lea el QR del carnet o escriba el número",
    val busy: Boolean = false,
    val done: Boolean = false,
)

data class AppState(
    val phase: Phase = Phase.LOGGED_OUT,
    val me: MeView? = null,
    val activity: ActivityView? = null,
    val online: Boolean = true,
    val pending: Long = 0,
    val cards: List<ScanCard> = emptyList(),
    val board: TeamBoardView? = null,
    val banner: Banner? = null,
    val input: Input = Input.CHIP,
    val tab: Tab = Tab.SCAN,
    val writeChip: WriteChip? = null,
    val busy: Boolean = false,
    val unlockAttempts: Int = 0,
) {
    /**
     * Checks a permission.
     * staff with SCAN, SCAN -> true
     */
    fun can(permission: PermissionView): Boolean =
        me?.let { it.isAdmin || permission in it.permissions } ?: false
}

/**
 * Everything the app does, as one state machine the screens observe.
 *
 * Recording always comes first [decision 3]: a tap is written to the Rust
 * outbox before any network call, the screen shows the name at once, and a
 * background loop sends queued scans oldest first and fills in the points
 * when answers arrive. Scanning never waits on the network.
 */
class Controller(
    private val scanner: Scanner,
    private val api: Api,
    private val store: SessionStore,
    private val sounds: Sounds,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val _state = MutableStateFlow(AppState())
    val state: StateFlow<AppState> = _state.asStateFlow()

    /** Wakes the sender as soon as a scan is queued. */
    private val flushSignal = Channel<Unit>(Channel.CONFLATED)

    /** Wake the activity check and the name-list sync when the server says they changed. */
    private val activityWake = Channel<Unit>(Channel.CONFLATED)
    private val rosterWake = Channel<Unit>(Channel.CONFLATED)

    private val _changes = MutableSharedFlow<String>(
        extraBufferCapacity = 16,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )

    /**
     * What the server says changed, as topic names ("churches", "scores"…),
     * or "all" after every reconnection. Admin screens reload on these.
     */
    val changes: SharedFlow<String> = _changes

    val admin = Admin(api) {
        say("La sesión terminó. Inicie sesión de nuevo.", error = true)
        forget()
    }

    private var activityEtag: String? = null

    /** The app is on screen; see [onShown] and [onHidden]. */
    private var shown = false

    /** Sends the queue. Runs while anyone is logged in, on screen or not. */
    private var sender: Job? = null

    /** Keeps the screen current: the activity, names, team board, change notices. */
    private var watchers: Job? = null

    init {
        store.load()?.let { saved ->
            api.token = saved.token
            _state.update { it.copy(phase = Phase.LOCKED, me = saved.me) }
            startLoops()
        }
        scope.launch { refreshPending() }
    }

    // --------------------------------------------------------------- login

    /**
     * Logs the user in.
     * ("ana", "secret") -> phase READY
     */
    fun login(username: String, password: String) = scope.launch {
        busy(true)
        try {
            val body = encodeLogin(username.trim(), password, Build.MODEL ?: "Android")
            val login = api.exchange("/v1/auth/login", body) { reply ->
                decodeLogin(reply.body).also {
                    scanner.observeClock(reply.sentAtMs, it.serverTimeMs, reply.receivedAtMs)
                }
            }
            api.token = login.token
            store.save(login.token, login.me)
            _state.update {
                it.copy(phase = Phase.READY, me = login.me, banner = null, unlockAttempts = 0)
            }
            startLoops()
        } catch (e: ApiException) {
            say(e.message ?: "No se pudo iniciar sesión", error = true)
        } catch (e: IOException) {
            say("Sin conexión con el servidor", error = true)
        } finally {
            busy(false)
        }
    }

    /**
     * Unlocks with code.
     * "1234" (matches hash) -> phase READY
     */
    fun unlock(code: String) = scope.launch {
        val me = state.value.me ?: return@launch
        val hash = me.accessCodeHash
        if (hash == null) {
            say("Sin código de acceso. Use su contraseña.", error = true)
            forget()
            return@launch
        }
        busy(true)
        val ok = withContext(Dispatchers.Default) { verifyAccessCode(code, hash) }
        busy(false)
        if (ok) {
            unlocked()
        } else {
            val attempts = state.value.unlockAttempts + 1
            if (attempts >= MAX_UNLOCK_ATTEMPTS) {
                say("Demasiados intentos. Inicie sesión de nuevo.", error = true)
                forget()
            } else {
                _state.update { it.copy(unlockAttempts = attempts) }
                say("Código incorrecto", error = true)
            }
        }
    }

    /**
     * Unlocks with biometric.
     * fingerprint ok -> phase READY
     */
    fun unlockWithBiometric() = scope.launch {
        if (state.value.phase == Phase.LOCKED) unlocked()
    }

    /**
     * Finishes unlocking app.
     * LOCKED -> READY, attempts = 0
     */
    private suspend fun unlocked() {
        _state.update { it.copy(phase = Phase.READY, unlockAttempts = 0, banner = null) }
        refreshMe()
    }

    /**
     * Locks the app.
     * READY -> LOCKED
     */
    fun lock() {
        _state.update {
            if (it.phase == Phase.READY) it.copy(phase = Phase.LOCKED, writeChip = null) else it
        }
    }

    /**
     * Logs the user out.
     * no pending scans -> back to login
     */
    fun logout() = scope.launch {
        val pending = state.value.pending
        if (pending > 0) {
            say("$pending registros sin enviar. Espere para salir.", error = true)
            return@launch
        }
        runCatching { api.post("/v1/auth/logout", null) {} }
        forget()
        io { scanner.clearRoster() }
    }

    /**
     * Forgets the session.
     * token "q8Z..." -> null, loops stopped
     */
    private fun forget() {
        store.clear()
        api.token = null
        sender?.cancel()
        sender = null
        watchers?.cancel()
        watchers = null
        // The reset below drops the activity on screen, so the tag naming it
        // must go too, or the next login is told "not modified" forever.
        activityEtag = null
        _state.update { AppState(pending = it.pending, banner = it.banner) }
    }

    /**
     * Refreshes current user.
     * new permission granted -> me updated
     */
    private suspend fun refreshMe() {
        try {
            val me = api.get("/v1/auth/me", ::decodeMe)
            api.token?.let { store.save(it, me) }
            _state.update { it.copy(me = me) }
        } catch (e: ApiException) {
            handle(e)
        } catch (_: IOException) {
            // Offline: keep the saved permissions until next time.
        }
    }

    // -------------------------------------------------------------- scanning

    /**
     * Handles NFC chip.
     * chip in range -> scan recorded
     */
    fun onTag(tag: Tag) {
        if (state.value.writeChip?.payload != null) {
            scope.launch { writeTo(tag) }
            return
        }
        val payload = runCatching { Tags.read(tag) }.getOrNull()
        scope.launch {
            if (payload == null) {
                reject(CardStatus.BAD_TAG, "Chip no reconocido")
                return@launch
            }
            val code = try {
                io { scanner.readChip(payload) }
            } catch (e: FfiException) {
                reject(CardStatus.BAD_TAG, "Chip no válido")
                return@launch
            }
            handleCode(code, ScanSource.NFC)
        }
    }

    /**
     * Handles QR code.
     * "UAJ4..." -> scan recorded
     */
    fun onQr(text: String) = scope.launch {
        val code = try {
            io { scanner.readQr(text) }
        } catch (e: FfiException) {
            reject(CardStatus.BAD_TAG, "Código QR no válido")
            return@launch
        }
        handleCode(code, ScanSource.QR)
    }

    /**
     * Records scanned code.
     * ("3fa2...", NFC) -> card SENDING, beep
     */
    private suspend fun handleCode(code: String, source: ScanSource) {
        val s = state.value
        if (s.phase != Phase.READY) return
        if (s.activity?.screen == ActivityScreen.TEAM) {
            say("Esta actividad es por equipos", error = true)
            sounds.error()
            return
        }

        val known = io { scanner.who(code) }
        val since = s.activity?.startedAtMs
        if (since != null && io { scanner.seenSince(code, since) }) {
            // A second read of the same shirt adds nothing [decision 5].
            addCard(ScanCard(UUID.randomUUID().toString(), CardStatus.LOCAL_DUPLICATE, known?.name, known?.number))
            sounds.duplicate()
            return
        }

        // Saved before any network call; nothing after this can lose it.
        // Stamped from time since boot, the clock the offset was measured with.
        val id = io { scanner.enqueue(code, source, SystemClock.elapsedRealtime(), System.currentTimeMillis()) }
        addCard(ScanCard(id, CardStatus.SENDING, known?.name, known?.number))
        sounds.read()
        refreshPending()
        flushSignal.trySend(Unit)
    }

    /**
     * Shows rejected scan.
     * (BAD_TAG, "Chip no válido") -> error card, beep
     */
    private fun reject(status: CardStatus, text: String) {
        addCard(ScanCard(UUID.randomUUID().toString(), status, text, null))
        sounds.error()
    }

    /**
     * Finds shirt number.
     * 17 -> NumberView(name = "Ana", ..)
     */
    suspend fun findNumber(number: Int): NumberView? = io { scanner.findNumber(number) }

    /**
     * Records typed number.
     * NumberView(17) -> scan with source TYPED
     */
    fun recordTyped(found: NumberView) = scope.launch { handleCode(found.code, ScanSource.TYPED) }

    /**
     * Cancels a scan recorded by mistake, from its card [decision 20]. The
     * card stays, marked as cancelled, so the person scanning sees it took.
     * (card of #12 with 10 points, "Camiseta equivocada") -> card CANCELLED, 10 removed
     */
    fun cancelCard(card: ScanCard, reason: String) = scope.launch {
        busy(true)
        val error = admin.attempt {
            val r = admin.cancelScan(card.id, reason)
            _state.update { s ->
                s.copy(
                    cards = s.cards.map {
                        if (it.id == card.id) it.copy(status = CardStatus.CANCELLED, points = r.removed, total = r.newTotal) else it
                    },
                )
            }
        }
        busy(false)
        if (error != null) say(error, error = true)
    }

    /**
     * Switches input mode.
     * Input.QR -> state.input = QR
     */
    fun setInput(input: Input) = _state.update { it.copy(input = input) }

    /**
     * Hides the banner.
     * banner "Error" -> banner = null
     */
    fun dismissBanner() = _state.update { it.copy(banner = null) }

    // ------------------------------------------------------------ team results

    /**
     * Saves team result.
     * (Team A, position 1, null) -> "Resultado guardado"
     */
    fun award(team: TeamCardView, position: Int?, points: Int?) = scope.launch {
        val activity = state.value.board?.activity ?: return@launch
        val body = encodeTeamAward(activity.id, team.teamId, position, points)
        busy(true)
        try {
            for (attempt in 1..AWARD_ATTEMPTS) {
                try {
                    val result = api.post("/v1/team-awards", body, ::decodeTeamAward)
                    say(awardText(result.outcome), error = !result.outcome.saved())
                    refreshBoard()
                    return@launch
                } catch (e: IOException) {
                    if (attempt == AWARD_ATTEMPTS) {
                        say("Sin conexión. Intente de nuevo.", error = true)
                    } else {
                        delay(1_500)
                    }
                }
            }
        } catch (e: ApiException) {
            handle(e)
        } finally {
            busy(false)
        }
    }

    /**
     * Checks award saved.
     * ALREADY_PROCESSED -> true
     */
    private fun AwardOutcome.saved() = this == AwardOutcome.OK || this == AwardOutcome.ALREADY_PROCESSED

    /**
     * Words award outcome.
     * ALREADY_AWARDED -> "Ya tiene resultado"
     */
    private fun awardText(outcome: AwardOutcome) = when (outcome) {
        AwardOutcome.OK, AwardOutcome.ALREADY_PROCESSED -> "Resultado guardado"
        AwardOutcome.ALREADY_AWARDED -> "Ya tiene resultado"
        AwardOutcome.NOT_TEAM_ACTIVITY -> "No es por equipos"
        AwardOutcome.NOT_RUNNING -> "Ya no está en curso"
        AwardOutcome.WRONG_STAGE -> "Equipo de otra etapa"
        AwardOutcome.NOT_ASSIGNED -> "Equipo no asignado"
        AwardOutcome.NO_POINTS_FOR_POSITION -> "Puesto sin puntos"
    }

    /**
     * Reloads team board.
     * () -> state.board = TeamBoardView(..)
     */
    private suspend fun refreshBoard() {
        try {
            val board = api.get("/v1/teams/board", ::decodeTeamBoard)
            _state.update { it.copy(board = board, online = true) }
        } catch (e: ApiException) {
            handle(e)
        } catch (_: IOException) {
            _state.update { it.copy(online = false) }
        }
    }

    // -------------------------------------------------------------- write chip

    /**
     * Opens write screen.
     * writeChip = null -> WriteChip()
     */
    fun openWriteChip() = _state.update { it.copy(writeChip = WriteChip()) }

    /**
     * Closes write screen.
     * WriteChip(..) -> null
     */
    fun closeWriteChip() = _state.update { it.copy(writeChip = null) }

    /**
     * Drops the loaded card, so another can be read.
     * WriteChip(#3, payload) -> WriteChip()
     */
    fun resetWriteChip() = _state.update { s ->
        if (s.writeChip?.busy == true) s else s.copy(writeChip = WriteChip())
    }

    /**
     * Loads chip payload.
     * 17 -> WriteChip(name = "Ana", payload = [46 bytes])
     */
    fun loadTag(number: Int) = scope.launch {
        _state.update { it.copy(writeChip = WriteChip(number = number, status = "Buscando…", busy = true)) }
        try {
            val tag = api.get("/v1/participants/by-number/$number/tag", ::decodeTag)
            _state.update {
                it.copy(
                    writeChip = WriteChip(
                        number = tag.number,
                        name = tag.name,
                        payload = tag.payload,
                        status = "Acerque el chip de #${tag.number} ${tag.name}",
                    ),
                )
            }
        } catch (e: ApiException) {
            val text = if (e.code == 404) "#$number no existe" else (e.message ?: "Error")
            _state.update { it.copy(writeChip = WriteChip(status = text)) }
        } catch (_: IOException) {
            _state.update { it.copy(writeChip = WriteChip(status = "Sin conexión con el servidor")) }
        }
    }

    /**
     * Loads the chip payload from an ID card's QR code. The QR text is the
     * same sealed payload a chip holds (crates/core/src/chip.rs), so it is
     * checked with this phone's key and written as is, with no server call.
     * Only a code on the cached name list is accepted, so a card from an
     * older import cannot reach a shirt.
     * "UAHG..." of #17 -> WriteChip(17, "Ana", payload = [46 bytes])
     */
    fun loadTagFromQr(text: String) = scope.launch {
        val current = state.value.writeChip ?: return@launch
        // A loaded card holds until its chip is written or the person
        // presses "Leer otro carnet": a camera that wanders onto the next
        // card on the sheet must never swap whose code goes on the chip.
        if (current.busy || (current.payload != null && !current.done)) return@launch
        val code = try {
            io { scanner.readQr(text) }
        } catch (e: FfiException) {
            sounds.error()
            _state.update { it.copy(writeChip = WriteChip(status = "QR no válido para este sistema")) }
            return@launch
        }
        val known = io { scanner.who(code) }
        if (known == null) {
            sounds.error()
            _state.update {
                it.copy(writeChip = WriteChip(status = "Este QR no está en la lista de participantes"))
            }
            return@launch
        }
        val payload = Base64.decode(text.trim(), Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)
        // The card just written is still in front of the camera.
        if (current.payload?.contentEquals(payload) == true) return@launch
        sounds.read()
        _state.update { s ->
            // Something else changed the screen while the code was checked.
            if (s.writeChip != current) return@update s
            s.copy(
                writeChip = WriteChip(
                    number = known.number,
                    name = known.name,
                    payload = payload,
                    status = "Acerque el chip de #${known.number} ${known.name}",
                ),
            )
        }
    }

    /**
     * Writes chip tag.
     * chip in range -> payload written and verified
     */
    private suspend fun writeTo(tag: Tag) {
        val chip = state.value.writeChip ?: return
        val payload = chip.payload ?: return
        _state.update { it.copy(writeChip = chip.copy(status = "Grabando… no retire el chip", busy = true)) }
        val result = io {
            runCatching {
                Tags.write(tag, payload)
                // Read it back from the chip itself, not the copy cached on arrival.
                check(Tags.read(tag, fresh = true)?.contentEquals(payload) == true) {
                    "El chip no quedó bien grabado"
                }
            }
        }
        val next = result.fold(
            onSuccess = {
                sounds.read()
                chip.copy(status = "Grabado: #${chip.number} ${chip.name}", busy = false, done = true)
            },
            onFailure = {
                sounds.error()
                chip.copy(status = "${it.message ?: "No se pudo grabar"}. Intente de nuevo.", busy = false)
            },
        )
        _state.update { it.copy(writeChip = next) }
    }

    // ------------------------------------------------------------ background

    /**
     * The app came on screen: bring it up to date and keep it so.
     * hidden for 10 min -> activity, names and team board checked at once
     */
    fun onShown() {
        shown = true
        startLoops()
    }

    /**
     * The app left the screen. It locks, and stops everything that only
     * keeps the screen current, which off screen would wake the phone every
     * few seconds for nothing. The queue keeps going out: a scan that
     * arrives after its ranking froze gets the default points.
     * READY -> LOCKED, activity checks and change notices stopped
     */
    fun onHidden() {
        shown = false
        lock()
        watchers?.cancel()
        watchers = null
    }

    /**
     * Starts background loops: the sender while logged in, the rest only
     * while on screen.
     * () -> sender, activity, roster, board, events running
     */
    private fun startLoops() {
        if (api.token == null) return
        if (sender?.isActive != true) sender = scope.launch { senderLoop() }
        if (shown && watchers?.isActive != true) {
            watchers = scope.launch {
                launch { activityLoop() }
                launch { rosterLoop() }
                launch { boardLoop() }
                launch { eventsLoop() }
            }
        }
    }

    /**
     * The server's time now, whatever the phone's clock says.
     * phone 5 min fast -> server time
     */
    fun serverNow(): Long = scanner.serverNowMs(SystemClock.elapsedRealtime(), System.currentTimeMillis())

    /**
     * Listens for changes.
     * "change: teams" -> onChanged("teams")
     */
    private suspend fun eventsLoop() {
        var backoff = MIN_BACKOFF_MS
        while (scope.isActive) {
            try {
                api.events("/v1/events") { event, data ->
                    backoff = MIN_BACKOFF_MS
                    // "ready" opens every stream: anything may have changed while away.
                    val topic = if (event == "ready") "all" else data
                    scope.launch { onChanged(topic) }
                }
            } catch (e: ApiException) {
                handle(e)
            } catch (_: IOException) {
                // Reconnect below.
            }
            delay(backoff)
            backoff = (backoff * 2).coerceAtMost(MAX_BACKOFF_MS)
        }
    }

    /**
     * Reacts to topic.
     * "participants" -> roster sync woken
     */
    private suspend fun onChanged(topic: String) {
        val all = topic == "all"
        if (all || topic == "activity" || topic == "schedule") activityWake.trySend(Unit)
        if (all || topic == "participants") rosterWake.trySend(Unit)
        if ((all || topic == "teams") && state.value.activity?.screen == ActivityScreen.TEAM) refreshBoard()
        if (all || topic == "users") refreshMe()
        _changes.emit(topic)
    }

    /**
     * Switches the tab.
     * Tab.BOARD -> state.tab = BOARD
     */
    fun setTab(tab: Tab) = _state.update { it.copy(tab = tab) }

    /**
     * Sends queued scans.
     * 3 pending -> POST /v1/scans -> 0 pending
     */
    private suspend fun senderLoop() {
        var backoff = MIN_BACKOFF_MS
        while (scope.isActive) {
            val body = io { scanner.nextBatchBody(BATCH.toUInt()) }
            if (body == null) {
                // Nothing to send until the next tap, which signals.
                flushSignal.receive()
                continue
            }
            try {
                val outcome = api.exchange("/v1/scans", body) { reply ->
                    scanner.applyResponse(reply.body, reply.sentAtMs, reply.receivedAtMs)
                }
                backoff = MIN_BACKOFF_MS
                applyOutcome(outcome)
            } catch (e: ApiException) {
                handle(e)
                delay(backoff)
                backoff = (backoff * 2).coerceAtMost(MAX_BACKOFF_MS)
            } catch (_: IOException) {
                _state.update { it.copy(online = false) }
                delay(backoff)
                backoff = (backoff * 2).coerceAtMost(MAX_BACKOFF_MS)
            }
        }
    }

    /**
     * Applies batch answer.
     * BatchOutcome(ok, duplicate) -> cards updated
     */
    private fun applyOutcome(outcome: BatchOutcome) {
        val byId = outcome.results.associateBy { it.clientScanId }
        // A scan answer can change the activity on screen; if it no longer
        // matches what the poll's tag describes, fetch it in full next time.
        if (outcome.current?.id != state.value.activity?.id) activityEtag = null
        var anyDuplicate = false
        _state.update { s ->
            s.copy(
                online = true,
                pending = outcome.pending.toLong(),
                activity = outcome.current,
                cards = s.cards.map { card ->
                    val r = byId[card.id] ?: return@map card
                    val status = when (r.outcome) {
                        ScanOutcome.OK, ScanOutcome.ALREADY_PROCESSED -> CardStatus.OK
                        ScanOutcome.DUPLICATE -> CardStatus.DUPLICATE.also { anyDuplicate = true }
                        ScanOutcome.UNKNOWN_CODE -> CardStatus.UNKNOWN_CODE
                        ScanOutcome.NO_ACTIVE_ACTIVITY -> CardStatus.NO_ACTIVITY
                    }
                    card.copy(
                        status = status,
                        name = r.participantName ?: card.name,
                        previous = r.previousTotal,
                        points = r.pointsAwarded,
                        total = r.newTotal,
                        position = r.position,
                    )
                },
            )
        }
        if (anyDuplicate) sounds.duplicate()
    }

    /**
     * Polls running activity, while on screen.
     * every few seconds -> state.activity = Relay
     */
    private suspend fun activityLoop() {
        while (scope.isActive) {
            try {
                // Null when the tag says nothing changed.
                val fresh = api.exchange("/v1/activity/current", etag = activityEtag) { reply ->
                    if (reply.notModified) {
                        reply.serverTimeMs?.let { scanner.observeClock(reply.sentAtMs, it, reply.receivedAtMs) }
                        null
                    } else {
                        ActivityCheck(
                            scanner.applyActivityStatus(reply.body, reply.sentAtMs, reply.receivedAtMs),
                            reply.etag,
                        )
                    }
                }
                if (fresh == null) {
                    _state.update { it.copy(online = true) }
                } else {
                    activityEtag = fresh.etag
                    _state.update { it.copy(activity = fresh.activity, online = true) }
                }
            } catch (e: ApiException) {
                handle(e)
            } catch (_: IOException) {
                _state.update { it.copy(online = false) }
            }
            // Sooner when the server announces a change.
            withTimeoutOrNull(ACTIVITY_POLL_MS) { activityWake.receive() }
        }
    }

    /**
     * Syncs name list.
     * since 40 -> roster version 42
     */
    private suspend fun rosterLoop() {
        while (scope.isActive) {
            try {
                val since = io { scanner.rosterSince() }
                val path = if (since == null) "/v1/roster" else "/v1/roster?since=$since"
                api.get(path) { scanner.applyRoster(it) }
            } catch (e: ApiException) {
                handle(e)
            } catch (_: IOException) {
                // Try again on the next round.
            }
            withTimeoutOrNull(ROSTER_POLL_MS) { rosterWake.receive() }
        }
    }

    /**
     * Polls team board.
     * team activity running -> board refreshed
     */
    private suspend fun boardLoop() {
        while (scope.isActive) {
            if (state.value.phase == Phase.READY && state.value.activity?.screen == ActivityScreen.TEAM) {
                refreshBoard()
            } else if (state.value.board != null) {
                _state.update { it.copy(board = null) }
            }
            delay(ACTIVITY_POLL_MS)
        }
    }

    // ----------------------------------------------------------------- helpers

    /**
     * Handles API error.
     * session gone -> "La sesión terminó..." and logout
     */
    private fun handle(e: ApiException) {
        when {
            e.sessionGone -> {
                say("La sesión terminó. Inicie sesión de nuevo.", error = true)
                forget()
            }
            e.mustUpdate -> say("Actualice la aplicación", error = true)
            else -> say(e.message ?: "Error del servidor", error = true)
        }
    }

    /**
     * Adds result card.
     * ScanCard(Ana) -> cards = [Ana, ..]
     */
    private fun addCard(card: ScanCard) {
        _state.update { it.copy(cards = (listOf(card) + it.cards).take(MAX_CARDS)) }
    }

    /**
     * Updates pending count.
     * outbox 3 -> state.pending = 3
     */
    private suspend fun refreshPending() {
        val n = io { scanner.pendingCount() }.toLong()
        _state.update { it.copy(pending = n) }
    }

    /**
     * Sets busy flag.
     * true -> state.busy = true
     */
    private fun busy(on: Boolean) = _state.update { it.copy(busy = on) }

    /**
     * Shows banner message.
     * ("Sin conexión", true) -> red banner
     */
    private fun say(text: String, error: Boolean) =
        _state.update { it.copy(banner = Banner(text, error)) }

    /**
     * Runs on IO.
     * { scanner.pendingCount() } -> 3 (off main thread)
     */
    private suspend fun <T> io(block: () -> T): T = withContext(Dispatchers.IO) { block() }

    /** A full answer to the activity check, with the tag naming it. */
    private class ActivityCheck(val activity: ActivityView?, val etag: String?)

    private companion object {
        const val MAX_UNLOCK_ATTEMPTS = 5
        const val AWARD_ATTEMPTS = 3
        const val BATCH = 20
        const val MAX_CARDS = 30
        const val MIN_BACKOFF_MS = 1_000L
        const val MAX_BACKOFF_MS = 15_000L
        const val ACTIVITY_POLL_MS = 5_000L
        const val ROSTER_POLL_MS = 60_000L
    }
}
