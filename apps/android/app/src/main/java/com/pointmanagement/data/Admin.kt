package com.pointmanagement.data

import uniffi.pm_ffi.ChurchView
import uniffi.pm_ffi.ControlResultView
import uniffi.pm_ffi.FfiException
import uniffi.pm_ffi.LeaderboardView
import uniffi.pm_ffi.ParticipantView
import uniffi.pm_ffi.ProgramStageView
import uniffi.pm_ffi.decodeChurches
import uniffi.pm_ffi.decodeControl
import uniffi.pm_ffi.decodeLeaderboard
import uniffi.pm_ffi.decodeParticipants
import uniffi.pm_ffi.decodeProgram
import uniffi.pm_ffi.decodeSaved
import uniffi.pm_ffi.encodeChurch
import uniffi.pm_ffi.encodeParticipant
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
    suspend fun program(): List<ProgramStageView> = decodeProgram(api.get("/v1/schedule").body)

    /**
     * Starts an activity.
     * 4 -> ControlResultView(outcome = OK)
     */
    suspend fun start(activityId: Int): ControlResultView =
        decodeControl(api.post("/v1/activities/$activityId/start", null).body)

    /**
     * Ends an activity.
     * 4 -> ControlResultView(outcome = OK)
     */
    suspend fun end(activityId: Int): ControlResultView =
        decodeControl(api.post("/v1/activities/$activityId/end", null).body)

    /**
     * Loads the leaderboard.
     * "ana" -> LeaderboardView(rows = [Ana P. 120])
     */
    suspend fun leaderboard(search: String): LeaderboardView {
        val q = search.trim()
        val filter = if (q.isEmpty()) "" else "&search=" + URLEncoder.encode(q, "UTF-8")
        return decodeLeaderboard(api.get("/v1/leaderboard?limit=200$filter").body)
    }

    /**
     * Loads participant list.
     * () -> [ParticipantView(number = 17), ..]
     */
    suspend fun participants(): List<ParticipantView> = decodeParticipants(api.get("/v1/participants").body)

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
        return decodeSaved(api.post(if (id == null) "/v1/participants" else "/v1/participants/$id", body).body)
    }

    /**
     * Loads church list.
     * () -> [ChurchView("Central"), ..]
     */
    suspend fun churches(): List<ChurchView> = decodeChurches(api.get("/v1/churches").body)

    /**
     * Saves a church.
     * (null, "Central", null) -> 5
     */
    suspend fun saveChurch(id: Int?, name: String, address: String?): Int {
        val body = encodeChurch(name.trim(), address?.trim()?.ifEmpty { null })
        return decodeSaved(api.post(if (id == null) "/v1/churches" else "/v1/churches/$id", body).body)
    }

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
