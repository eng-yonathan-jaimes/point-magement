package com.pointmanagement.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.pointmanagement.data.Banner
import com.pointmanagement.data.Controller
import com.pointmanagement.data.Phase

val Accent = Color(0xFFF5C542)
val Ok = Color(0xFF4BA36B)
val Warn = Color(0xFFD1893A)
val Bad = Color(0xFFD4574E)
val Muted = Color(0xFF9AA3B2)

private val Scheme = darkColorScheme(
    primary = Accent,
    onPrimary = Color(0xFF12141A),
    background = Color(0xFF12141A),
    surface = Color(0xFF1B1F28),
    surfaceVariant = Color(0xFF232833),
    onSurface = Color(0xFFE8EAF0),
    error = Bad,
)

/**
 * Picks root screen.
 * phase LOCKED -> UnlockScreen
 */
@Composable
fun AppRoot(
    controller: Controller,
    nfcPresent: Boolean,
    nfcEnabled: () -> Boolean,
    canUseBiometric: () -> Boolean,
    onBiometric: () -> Unit,
) {
    val state by controller.state.collectAsStateWithLifecycle()

    MaterialTheme(colorScheme = Scheme) {
        Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
            Column(Modifier.safeDrawingPadding().imePadding()) {
                Box(Modifier.weight(1f)) {
                    when {
                        state.phase == Phase.LOGGED_OUT -> LoginScreen(state.busy, controller::login)
                        state.phase == Phase.LOCKED -> UnlockScreen(
                            name = state.me?.displayName.orEmpty(),
                            busy = state.busy,
                            onUnlock = controller::unlock,
                            biometric = canUseBiometric(),
                            onBiometric = onBiometric,
                            onLogout = { controller.logout() },
                        )
                        state.writeChip != null -> WriteChipScreen(state.writeChip!!, controller)
                        else -> HomeScreen(state, controller, nfcPresent, nfcEnabled)
                    }
                }
                state.banner?.let { BannerBar(it, controller::dismissBanner) }
            }
        }
    }
}

/**
 * Shows banner bar.
 * Banner("Sin conexión", error) -> red bar with close
 */
@Composable
private fun BannerBar(banner: Banner, onDismiss: () -> Unit) {
    Surface(color = if (banner.isError) Bad else Ok, modifier = Modifier.fillMaxWidth()) {
        TextButton(onClick = onDismiss, modifier = Modifier.padding(horizontal = 8.dp)) {
            Text(banner.text, color = Color.White)
        }
    }
}

/**
 * Shows login form.
 * ("ana", "secret") -> onLogin("ana", "secret")
 */
@Composable
private fun LoginScreen(busy: Boolean, onLogin: (String, String) -> Unit) {
    var user by remember { mutableStateOf("") }
    var pass by remember { mutableStateOf("") }
    var shown by remember { mutableStateOf(false) }

    Column(
        Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
    ) {
        Text("Gestión de Puntos", style = MaterialTheme.typography.headlineMedium, color = Accent)
        OutlinedTextField(
            value = user,
            onValueChange = { user = it },
            label = { Text("Usuario") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = pass,
            onValueChange = { pass = it },
            label = { Text("Contraseña") },
            singleLine = true,
            visualTransformation = if (shown) VisualTransformation.None else PasswordVisualTransformation(),
            trailingIcon = { ShowToggle(shown) { shown = !shown } },
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
            modifier = Modifier.fillMaxWidth(),
        )
        Button(
            onClick = { onLogin(user, pass) },
            enabled = !busy && user.isNotBlank() && pass.isNotBlank(),
            modifier = Modifier.fillMaxWidth(),
        ) { Text(if (busy) "Entrando…" else "Entrar") }
    }
}

/**
 * Toggles password visibility.
 * shown = false -> eye icon
 */
@Composable
private fun ShowToggle(shown: Boolean, onToggle: () -> Unit) {
    TextButton(onClick = onToggle) { Text(if (shown) "Ocultar" else "Mostrar") }
}

/**
 * Shows unlock screen.
 * code "1234" -> unlock
 */
@Composable
private fun UnlockScreen(
    name: String,
    busy: Boolean,
    onUnlock: (String) -> Unit,
    biometric: Boolean,
    onBiometric: () -> Unit,
    onLogout: () -> Unit,
) {
    var code by remember { mutableStateOf("") }
    var shown by remember { mutableStateOf(false) }

    // Offer the fingerprint as soon as the lock appears, once; after a
    // cancel the code field and the button below remain.
    LaunchedEffect(Unit) { if (biometric) onBiometric() }

    Column(
        Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
    ) {
        Text(name, style = MaterialTheme.typography.headlineSmall)
        Text("Escriba su código de acceso", color = MaterialTheme.colorScheme.onSurface)
        OutlinedTextField(
            value = code,
            onValueChange = { input -> code = input.filter(Char::isDigit).take(8) },
            label = { Text("Código") },
            singleLine = true,
            visualTransformation = if (shown) VisualTransformation.None else PasswordVisualTransformation(),
            trailingIcon = { ShowToggle(shown) { shown = !shown } },
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword),
            modifier = Modifier.fillMaxWidth(),
        )
        Button(
            onClick = {
                onUnlock(code)
                code = ""
            },
            enabled = !busy && code.length >= 4,
            modifier = Modifier.fillMaxWidth(),
        ) { Text("Desbloquear") }
        if (biometric) {
            OutlinedButton(onClick = onBiometric, modifier = Modifier.fillMaxWidth()) {
                Text("Usar huella o rostro")
            }
        }
        TextButton(onClick = onLogout) { Text("Entrar con otro usuario") }
    }
}
