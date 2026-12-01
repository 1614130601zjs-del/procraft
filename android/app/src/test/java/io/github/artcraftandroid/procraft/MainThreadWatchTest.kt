package io.github.artcraftandroid.procraft

import io.github.artcraftandroid.procraft.MainThreadWatch.STALL_MS
import io.github.artcraftandroid.procraft.MainThreadWatch.Stalls.Told
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/**
 * #448: a freeze of the app's own thread goes in the log once it has lasted [STALL_MS], once however long it goes on,
 * then how long it lasted once the thread answers; a thread that answers each time it is asked tells nothing.
 */
class MainThreadWatchTest {
    @Test
    fun aThreadThatAnswersTellsNothing() {
        val stalls = MainThreadWatch.Stalls()
        var now = 1_000L
        repeat(100) {
            // answered just after each ask, looked at half a second later
            val answered = now + 3
            now += MainThreadWatch.LOOK_MS
            assertNull(stalls.look(now, answered))
        }
    }

    @Test
    fun aStallIsToldOnceThenHowLongItLasted() {
        val stalls = MainThreadWatch.Stalls()
        val answered = 10_000L
        // looked at every half second while it doesn't answer: told once, at two seconds (the watch looks more often,
        // which changes nothing of when a stall is told)
        val told = (1..12).mapNotNull { stalls.look(answered + it * 500L, answered) }
        assertEquals(listOf<Told>(Told.Stalled(STALL_MS)), told)
        // it answers 6.2 s after its last answer: told how long it was gone, and nothing after
        assertEquals(Told.Answered(6_200L), stalls.look(answered + 6_500L, answered + 6_200L))
        assertNull(stalls.look(answered + 7_000L, answered + 6_600L))
        // a second freeze is told again
        assertEquals(Told.Stalled(2_100L), stalls.look(answered + 8_700L, answered + 6_600L))
    }

    @Test
    fun aShortHitchIsNotTold() {
        val stalls = MainThreadWatch.Stalls()
        assertNull(stalls.look(1_000L + STALL_MS - 1, 1_000L))
        assertNull(stalls.look(1_000L + STALL_MS + 100, 1_000L + STALL_MS + 50))
    }
}
