package io.github.artcraftandroid.procraft.canvas

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test

class PadLandingTest {
    /**
     * #470: on the drawing pad, the first pointer down begins a stroke; a pen coming down on a
     * finger's stroke (a hand resting on the pad) takes it over; a finger on any stroke, and a pen
     * on a pen's, wait for it to lift. Only the first pointer down ever drew, so a pen coming down
     * while a hand rested on the pad drew nothing.
     */
    @Test
    fun aPenComingDownOnAHandRestingOnThePadDraws() {
        assertEquals(PadLanding.BEGINS, padLanding(drawing = false, byPen = false, pen = true))
        assertEquals(PadLanding.BEGINS, padLanding(drawing = false, byPen = false, pen = false))
        assertEquals(PadLanding.TAKES_OVER, padLanding(drawing = true, byPen = false, pen = true))
        assertEquals(PadLanding.IGNORED, padLanding(drawing = true, byPen = false, pen = false))
        assertEquals(PadLanding.IGNORED, padLanding(drawing = true, byPen = true, pen = false))
        assertEquals(PadLanding.IGNORED, padLanding(drawing = true, byPen = true, pen = true))
    }

    /**
     * #515: a pad view's surface going away lets the pad's window go only if this view gave the pad
     * its surface, the pad is still the studio's, and no other view has taken it over since: a stale
     * view letting go of the live pad's window froze the pad on its last frame.
     */
    @Test
    fun aPadViewGoingLetsGoOnlyOfThePadItHolds() {
        val pad = Any()
        val view = Any()
        val other = Any()
        assertSame(pad, padToDetach(attachedTo = pad, current = pad, holder = view, view = view))
        // never attached (its surface never came, or the window wasn't taken)
        assertNull(padToDetach<Any>(attachedTo = null, current = pad, holder = view, view = view))
        // the studio closed (its pad let go and gone), or opened again on a pad of its own
        assertNull(padToDetach(attachedTo = pad, current = null, holder = null, view = view))
        assertNull(padToDetach(attachedTo = pad, current = Any(), holder = other, view = view))
        // another view took the same pad over
        assertNull(padToDetach(attachedTo = pad, current = pad, holder = other, view = view))
    }
}
