package io.github.artcraftandroid.procraft.canvas

import org.junit.Assert.assertEquals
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
}
