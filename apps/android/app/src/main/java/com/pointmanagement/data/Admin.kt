package com.pointmanagement.data

import uniffi.pm_ffi.CancelResultView
import uniffi.pm_ffi.ChurchView
import uniffi.pm_ffi.ControlResultView
import uniffi.pm_ffi.FfiException
import uniffi.pm_ffi.LeaderboardView
import uniffi.pm_ffi.ParticipantView
import uniffi.pm_ffi.PointHistoryView
import uniffi.pm_ffi.PointsAdjustedView
import uniffi.pm_ffi.ProgramStageView
import uniffi.pm_ffi.decodeCancelScan
import uniffi.pm_ffi.decodeChurches
import uniffi.pm_ffi.decodeControl
import uniffi.pm_ffi.decodeLeaderboard
import uniffi.pm_ffi.decodeParticipants
import uniffi.pm_ffi.decodePointHistory
import uniffi.pm_ffi.decodePointsAdjusted
import uniffi.pm_ffi.decodeProgram
import uniffi.pm_ffi.decodeSaved
import uniffi.pm_ffi.encodeCancelScan
import uniffi.pm_ffi.encodeChurch
import uniffi.pm_ffi.encodeParticipant
import uniffi.pm_ffi.encodePointsAdjustment
import java.io.IOException
import java.net.URLEncoder

/**
 * The calls behind the admin screens: the live program, the leaderboard,
 * participants and churches. Every rule is the server's, the same one the
 * web panel calls, so phone and desktop cannot disagree on who may do what.
 * Unlike scanning these need a connection; nothing is queued.
 */
class Admin(private val api: Api, private val sessionGone: () -> Unit) {

    /**
     * Loads event program.
     * () -> [ProgramStageView("Day 1"), ..]
     */
    suspend fun program(): List<ProgramStageView> = api.get("/v1/schedule", ::decodeProgram)

    /**
     * Starts an activity.
     * 4 -> ControlResultView(outcome = OK)
     */
    suspend fun start(activityId: Int): ControlResultView =
        api.post("/v1/activities/$activityId/start", null, ::decodeControl)

    /**
     * Ends an activity.
     * 4 -> ControlResultView(outcome = OK)
     */
    suspend fun end(activityId: Int): ControlResultView =
        api.post("/v1/activities/$activityId/end", null, ::decodeControl)

    /**
     * Loads the leaderboard.
     * "ana" -> LeaderboardView(rows = [Ana P. 120])
     */
    suspend fun leaderboard(search: String): LeaderboardView {
        val q = search.trim()
        val filter = if (q.isEmpty()) "" else "&search=" + URLEncoder.encode(q, "UTF-8")
        return api.get("/v1/leaderboard?limit=200$filter", ::decodeLeaderboard)
    }

    /**
     * Loads participant list.
     * () -> [ParticipantView(number = 17), ..]
     */
    suspend fun participants(): List<ParticipantView> = api.get("/v1/participants", ::decodeParticipants)

    /**
     * Saves a participant.
     * (id = null, "Ana", number = null) -> 42
     */
    suspend fun saveParticipant(
        id: Int?,
        number: Int?,
        firstName: String,
        lastName: String,
        age: Int?,
        churchId: Int?,
        active: Boolean,
    ): Int {
        val body = encodeParticipant(number, firstName.trim(), lastName.trim(), age, churchId, active)
        return api.post(if (id == null) "/v1/participants" else "/v1/participants/$id", body, ::decodeSaved)
    }

    /**
     * Loads church list.
     * () -> [ChurchView("Central"), ..]
     */
    suspend fun churches(): List<ChurchView> = api.get("/v1/churches", ::decodeChurches)

    /**
     * Saves a church.
     * (null, "Central", null) -> 5
     */
    suspend fun saveChurch(id: Int?, name: String, address: String?): Int {
        val body = encodeChurch(name.trim(), address?.trim()?.ifEmpty { null })
        return api.post(if (id == null) "/v1/churches" else "/v1/churches/$id", body, ::decodeSaved)
    }

    /**
     * Loads a participant's points ledger: all of it, or, given the history
     * already [held], only the rows written since. The server answers in
     * full instead when rows already held have changed (a new revision).
     * (17, null) -> PointHistoryView(total = 35, entries = [..]); (17, held) -> rows after its newest
     */
    suspend fun history(participantId: Int, held: PointHistoryView?): PointHistoryView {
        val since = held?.let { "?after=${it.entries.firstOrNull()?.id ?: 0}&revision=${it.revision}" } ?: ""
        return api.get("/v1/participants/$participantId/history$since", ::decodePointHistory)
    }

    /**
     * Adds (positive) or removes (negative) points by hand. Reuse [requestId]
     * when retrying the same change: the server counts it once.
     * (17, "9f3c…", -10, "Se salió") -> PointsAdjustedView(applied = 5, newTotal = 0)
     */
    suspend fun adjustPoints(participantId: Int, requestId: String, delta: Int, reason: String): PointsAdjustedView {
        val body = encodePointsAdjustment(requestId, delta, reason.trim())
        return api.post("/v1/participants/$participantId/points", body, ::decodePointsAdjusted)
    }

    /**
     * Cancels a scan recorded by mistake; [scan] is a ledger row's id or a scan card's.
     * ("0b7e…", "Camiseta equivocada") -> CancelResultView(removed = 10)
     */
    suspend fun cancelScan(scan: String, reason: String): CancelResultView =
        api.post("/v1/scans/cancel", encodeCancelScan(scan, reason.trim()), ::decodeCancelScan)

    /**
     * Runs, returns error.
     * failing call -> "Sin conexión", success -> null
     */
    suspend fun attempt(call: suspend () -> Unit): String? =
        try {
            call()
            null
        } catch (e: ApiException) {
            if (e.sessionGone) sessionGone()
            e.message ?: "Error del servidor"
        } catch (_: IOException) {
            "Sin conexión con el servidor"
        } catch (_: FfiException) {
            "No se pudo leer la respuesta del servidor"
        }
}
