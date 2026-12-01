package org.summit.android

import org.junit.Assert.*
import org.junit.Test

class LifecycleTest {
    @Test fun normalStartAndStopWaitsForJoin() {
        val state = Lifecycle()
        state.start()
        assertEquals(Lifecycle.Phase.WAITING_FOR_LINK, state.phase)
        val token = state.linkReady()!!
        state.started(token)
        assertEquals(Lifecycle.Phase.RUNNING, state.phase)
        state.stop()
        assertEquals(Lifecycle.Phase.STOPPING, state.phase)
        state.joined(token)
        assertEquals(Lifecycle.Phase.STOPPED, state.phase)
    }
    @Test fun stopDuringStartupIgnoresLateStart() {
        val state = Lifecycle(); state.start(); val token = state.linkReady()!!
        state.stop(); state.started(token)
        assertEquals(Lifecycle.Phase.STOPPING, state.phase)
        state.joined(token); state.started(token)
        assertEquals(Lifecycle.Phase.STOPPED, state.phase)
    }
    @Test fun linkLossJoinsBeforeRetryAndRejectsOldGeneration() {
        val state = Lifecycle(); state.start(); val old = state.linkReady()!!
        state.started(old); state.linkLost(old)
        assertNull(state.linkReady())
        state.joined(old)
        val current = state.linkReady()!!
        assertNotEquals(old, current)
        state.started(old); state.joined(old)
        assertEquals(Lifecycle.Phase.STARTING, state.phase)
        state.started(current)
        assertEquals(Lifecycle.Phase.RUNNING, state.phase)
    }
    @Test fun stopOverridesLinkRetryAndFailure() {
        val state = Lifecycle(); state.start(); val token = state.linkReady()!!
        state.failed(token, "native startup"); state.stop(); state.joined(token)
        assertEquals(Lifecycle.Phase.STOPPED, state.phase)
        assertNull(state.failure)
    }
    @Test fun failureWaitsForCleanupAndCanRetry() {
        val state = Lifecycle(); state.start(); val token = state.linkReady()!!
        state.failed(token, "native exit")
        assertEquals(Lifecycle.Phase.STOPPING, state.phase)
        state.joined(token)
        assertEquals(Lifecycle.Phase.FAILED, state.phase)
        assertEquals("native exit", state.failure)
        state.start()
        assertNull(state.failure)
        assertEquals(Lifecycle.Phase.WAITING_FOR_LINK, state.phase)
    }
    @Test fun stopWhileWaitingInvalidatesCallbacks() {
        val state = Lifecycle(); state.start(); val old = state.generation
        state.stop(); state.start(); state.linkReady(); state.started(old)
        assertEquals(Lifecycle.Phase.STARTING, state.phase)
    }
}
