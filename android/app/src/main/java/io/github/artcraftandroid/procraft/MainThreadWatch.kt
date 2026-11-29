package io.github.artcraftandroid.procraft

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/**
 * Says in the log when the app's own thread stops answering for a while, and where it was, while the app is in
 * front: it is asked to answer every [LOOK_MS], and once it has kept the asker waiting [STALL_MS] its place is told
 * (the stack it is in), then again how long it was gone once it answers. Before Android 11 the system keeps no
 * account of an app it closed as not responding, and a log shared after such a freeze said nothing of it (#448).
 */
object MainThreadWatch {
    /** How often the app's thread is asked to answer, ms. */
    const val LOOK_MS = 500L

    /** How long it may keep the asker waiting before that is told, ms. */
    const val STALL_MS = 2000L

    /** How many of the stack's frames are told. */
    private const val FRAMES_TOLD = 40

    @Volatile
    private var watcher: Thread? = null

    /** Watches from now on (the app came to the front); once at a time. */
    @Synchronized
    fun start() {
        if (watcher != null) return
        val main = Looper.getMainLooper()
        val handler = Handler(main)
        watcher = Thread({ watch(handler, main.thread) }, "procraft-main-watch").apply {
            isDaemon = true
            start()
        }
    }

    /** Stops watching (the app went away): an app out of sight wakes for nothing. */
    @Synchronized
    fun stop() {
        watcher?.interrupt()
        watcher = null
    }

    private fun watch(handler: Handler, main: Thread) {
        val stalls = Stalls()
        val answered = AtomicLong(SystemClock.uptimeMillis())
        val asked = AtomicBoolean(false)
        try {
            while (watcher === Thread.currentThread()) {
                // asked again only once it has answered, so a stalled thread's queue doesn't fill with asks
                if (asked.compareAndSet(false, true)) {
                    handler.post {
                        answered.set(SystemClock.uptimeMillis())
                        asked.set(false)
                    }
                }
                Thread.sleep(LOOK_MS)
                when (val told = stalls.look(SystemClock.uptimeMillis(), answered.get())) {
                    is Stalls.Told.Stalled -> AppLog.w("ProCraft", "the app's thread hasn't answered for ${told.ms} ms; it is at:\n${stackOf(main)}")
                    is Stalls.Told.Answered -> AppLog.w("ProCraft", "the app's thread answered again after ${told.ms} ms")
                    null -> Unit
                }
            }
        } catch (_: InterruptedException) {
            // stopped
        }
    }

    private fun stackOf(thread: Thread): String =
        thread.stackTrace.take(FRAMES_TOLD).joinToString("\n") { "    at $it" }.ifEmpty { "    (no frames)" }

    /**
     * When a watch tells of the app's thread: once it has kept the asker waiting [STALL_MS] (a stall told once, however
     * long it goes on), and once it answers again after a stall told. [look] is given the time now and when it last
     * answered (ms, the same clock).
     */
    class Stalls {
        sealed interface Told {
            /** It hasn't answered for [ms]. */
            data class Stalled(val ms: Long) : Told

            /** It answered after [ms] without. */
            data class Answered(val ms: Long) : Told
        }

        /** When the stall being told began (its last answer before it), if one is told. */
        private var since: Long? = null

        fun look(now: Long, answered: Long): Told? {
            val told = since
            return when {
                told != null && answered > told -> {
                    since = null
                    Told.Answered(answered - told)
                }
                told == null && now - answered >= STALL_MS -> {
                    since = answered
                    Told.Stalled(now - answered)
                }
                else -> null
            }
        }
    }
}
