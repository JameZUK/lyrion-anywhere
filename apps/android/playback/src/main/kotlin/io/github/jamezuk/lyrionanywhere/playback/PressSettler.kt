package io.github.jamezuk.lyrionanywhere.playback

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Holds what a press of play or pause asked for until the player's own state shows it.
 *
 * A command is answered before the state that follows from it arrives. A session that went by
 * its state in between would report "paused, playing, paused" for one press, and a headset
 * that keeps the middle one sends "pause" again when its button is pressed to resume (#81).
 */
internal class PressSettler(private val timeoutMs: Long = SETTLE_MS) {
    private val latest = MutableStateFlow(0)

    /** A press: from now on, any earlier one no longer waits. */
    fun press(): Int = (latest.value + 1).also { latest.value = it }

    /**
     * Wait until [states] [shows] what [press] asked for, a newer press replaces it, or its
     * time is up (the command was lost: the truth is shown again).
     */
    suspend fun <T> settle(press: Int, states: StateFlow<T>, shows: (T) -> Boolean) {
        withTimeoutOrNull(timeoutMs) {
            combine(states, latest) { s, newest -> newest != press || shows(s) }.first { it }
        }
    }

    companion object {
        /** Longer than a slow server takes to report a change it has already accepted. */
        const val SETTLE_MS = 3_000L
    }
}
