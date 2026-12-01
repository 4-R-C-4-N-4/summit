package org.summit.android

/** Pure state machine. Call on one serialized executor; asynchronous results carry a generation. */
internal class Lifecycle {
    enum class Phase { STOPPED, WAITING_FOR_LINK, STARTING, RUNNING, STOPPING, FAILED }
    enum class AfterStop { STOPPED, WAITING_FOR_LINK, FAILED }
    var phase = Phase.STOPPED
        private set
    var generation = 0L
        private set
    var failure: String? = null
        private set
    private var afterStop = AfterStop.STOPPED

    fun start() {
        if (phase != Phase.STOPPED && phase != Phase.FAILED) return
        failure = null
        generation++
        phase = Phase.WAITING_FOR_LINK
    }
    fun linkReady(): Long? {
        if (phase != Phase.WAITING_FOR_LINK) return null
        phase = Phase.STARTING
        return generation
    }
    fun started(token: Long) {
        if (token == generation && phase == Phase.STARTING) phase = Phase.RUNNING
    }
    fun stop() {
        if (phase == Phase.STOPPED) return
        if (phase == Phase.STOPPING) { afterStop = AfterStop.STOPPED; failure = null; return }
        if (phase == Phase.STARTING || phase == Phase.RUNNING) {
            afterStop = AfterStop.STOPPED
            phase = Phase.STOPPING
        } else {
            generation++
            failure = null
            phase = Phase.STOPPED
        }
    }
    fun linkLost(token: Long) {
        if (token != generation || (phase != Phase.STARTING && phase != Phase.RUNNING)) return
        afterStop = AfterStop.WAITING_FOR_LINK
        phase = Phase.STOPPING
    }
    fun failed(token: Long, stage: String) {
        if (token != generation || (phase != Phase.STARTING && phase != Phase.RUNNING)) return
        failure = stage
        afterStop = AfterStop.FAILED
        phase = Phase.STOPPING
    }
    /** Called only after cancellation, shutdown and join have completed. */
    fun joined(token: Long) {
        if (token != generation || phase != Phase.STOPPING) return
        generation++
        phase = when (afterStop) {
            AfterStop.STOPPED -> Phase.STOPPED
            AfterStop.WAITING_FOR_LINK -> Phase.WAITING_FOR_LINK
            AfterStop.FAILED -> Phase.FAILED
        }
    }
}
