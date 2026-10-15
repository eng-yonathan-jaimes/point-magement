package com.pointmanagement.data

import android.content.Context
import uniffi.pm_ffi.MeView
import uniffi.pm_ffi.PermissionView

/**
 * The login that survives the app closing: the bearer token, who it
 * belongs to, and the hash of their access code for unlocking offline.
 *
 * Kept in app-private storage. The token is the only secret here, and it
 * can be revoked from the admin panel if the phone is lost.
 */
class SessionStore(context: Context) {
    private val prefs = context.getSharedPreferences("session", Context.MODE_PRIVATE)

    data class Saved(val token: String, val me: MeView)

    /**
     * Loads saved session.
     * prefs -> Saved(token = "q8Z...", me = ..) or null
     */
    fun load(): Saved? {
        val token = prefs.getString("token", null) ?: return null
        val me = MeView(
            id = prefs.getInt("id", 0),
            displayName = prefs.getString("name", "") ?: "",
            isAdmin = prefs.getBoolean("admin", false),
            permissions = prefs.getString("permissions", "")
                .orEmpty()
                .split(',')
                .filter { it.isNotBlank() }
                .mapNotNull { runCatching { PermissionView.valueOf(it) }.getOrNull() },
            accessCodeHash = prefs.getString("code_hash", null),
        )
        return Saved(token, me)
    }

    /**
     * Saves the session.
     * ("q8Z...", me) -> stored in prefs
     */
    fun save(token: String, me: MeView) {
        prefs.edit()
            .putString("token", token)
            .putInt("id", me.id)
            .putString("name", me.displayName)
            .putBoolean("admin", me.isAdmin)
            .putString("permissions", me.permissions.joinToString(",") { it.name })
            .putString("code_hash", me.accessCodeHash)
            .apply()
    }

    /**
     * Clears saved session.
     * Saved(..) -> null
     */
    fun clear() {
        prefs.edit().clear().apply()
    }
}
