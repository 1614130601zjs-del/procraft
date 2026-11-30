package io.github.artcraftandroid.procraft.ui

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.unit.dp
import io.github.artcraftandroid.procraft.canvas.QuickRing
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class QuickMenuFitTest {
    @Test
    fun theRingStaysOnAWideScreen() {
        // a press near the corner: the whole ring is brought onto the screen
        assertEquals(276.5.dp to 117.dp, ringCentre(10.dp, 10.dp, 1067.dp, 712.dp))
        assertEquals(500.dp to 300.dp, ringCentre(500.dp, 300.dp, 1067.dp, 712.dp))
    }

    @Test
    fun aWindowTooSmallForTheRingTakesItInItsMiddle() {
        // half of a split screen, and a phone: no range to keep it in, so the middle (this threw)
        assertEquals(265.dp to 300.dp, ringCentre(10.dp, 300.dp, 530.dp, 712.dp))
        assertEquals(205.dp to 100.dp, ringCentre(400.dp, 50.dp, 410.dp, 200.dp))
    }

    @Test
    fun aValueIsKeptWithinItsRangeOrHalfwayBetweenAnEmptyOnesEnds() {
        assertEquals(8.dp, 2.dp.within(8.dp, 100.dp))
        assertEquals(100.dp, 120.dp.within(8.dp, 100.dp))
        assertEquals(54.dp, 8.dp.within(100.dp, 8.dp))
    }

    @Test
    fun theTouchThatOpenedTheMenuIsReadInPointsFromTheRingAsDrawn() {
        // opened near the corner at 2.5 pixels a point, the ring brought onto the screen: where the
        // touch opened it, and the upper right button's middle, in points from the ring's middle
        // (the core's quick_menu_aim reads them so)
        val perPoint = 2.5f
        val (cx, cy) = ringCentre(10.dp, 10.dp, 1067.dp, 712.dp)
        val ring = QuickRing(Offset(cx.value * perPoint, cy.value * perPoint), perPoint)
        assertEquals(Offset(-266.5f, -107f), ring.points(Offset(25f, 25f)))
        assertEquals(Offset(191f, -39f), ring.points(Offset((276.5f + 191f) * perPoint, (117f - 39f) * perPoint)))
        // a ring of no size reads nothing
        assertNull(QuickRing(Offset.Zero, 0f).points(Offset(5f, 5f)))
    }
}
