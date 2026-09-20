package com.pointmanagement.ui

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.pointmanagement.data.PointRepository
import com.pointmanagement.data.operatorMessage
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.pm_ffi.MemberView

data class UiState(
    val members: List<MemberView> = emptyList(),
    val selected: String? = null,
    val deviceId: String = "",
    val hasPending: Boolean = false,
    val busy: Boolean = false,
    /** Last thing that happened, shown in the status bar. */
    val message: String = "",
    val messageIsError: Boolean = false,
) {
    val selectedMember: MemberView?
        get() = members.firstOrNull { it.id == selected }
}

class MembersViewModel(private val repo: PointRepository) : ViewModel() {

    private val _state = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _state.asStateFlow()

    init {
        viewModelScope.launch {
            _state.update { it.copy(deviceId = repo.deviceId()) }
            refresh()
        }
    }

    fun select(id: String) = _state.update { it.copy(selected = id) }

    fun register(name: String) = act("added $name") {
        require(name.isNotBlank()) { "enter a name" }
        repo.register(name.trim())
    }

    fun earn(amount: UInt, reason: String) = act("points added") {
        repo.earn(requireSelection(), amount, reason.ifBlank { "manual entry" })
    }

    fun spend(amount: UInt, reason: String) = act("points redeemed") {
        repo.spend(requireSelection(), amount, reason.ifBlank { "manual entry" })
    }

    fun sync() = viewModelScope.launch {
        _state.update { it.copy(busy = true, message = "syncing...", messageIsError = false) }
        try {
            val report = repo.sync()
            refresh()

            if (report.rejected.isEmpty()) {
                report("pushed ${report.pushed}, pulled ${report.pulled}", isError = false)
            } else {
                // Rejections are work this device did that the server would
                // not take. They are surfaced as an error, not folded into
                // a success line, because someone has to re-do them.
                val detail = report.rejected.joinToString("\n") { "${it.code}: ${it.detail}" }
                report(
                    "pushed ${report.pushed}, pulled ${report.pulled}, " +
                        "${report.rejected.size} rejected\n$detail",
                    isError = true,
                )
            }
        } catch (e: Exception) {
            report(e.operatorMessage(), isError = true)
        } finally {
            _state.update { it.copy(busy = false) }
        }
    }

    private fun requireSelection(): String =
        checkNotNull(_state.value.selected) { "select a member first" }

    private fun act(success: String, block: suspend () -> Unit) {
        viewModelScope.launch {
            _state.update { it.copy(busy = true) }
            try {
                block()
                refresh()
                report(success, isError = false)
            } catch (e: Exception) {
                report(e.operatorMessage(), isError = true)
            } finally {
                _state.update { it.copy(busy = false) }
            }
        }
    }

    private suspend fun refresh() {
        val members = repo.members()
        val pending = repo.hasPending()
        _state.update { current ->
            current.copy(
                members = members,
                hasPending = pending,
                selected = current.selected?.takeIf { id -> members.any { it.id == id } },
            )
        }
    }

    private fun report(message: String, isError: Boolean) =
        _state.update { it.copy(message = message, messageIsError = isError) }
}
