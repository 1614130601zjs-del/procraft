package io.github.artcraftandroid.procraft.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Discord (the library's swipes not animating): a brush's row swiped left shows its buttons only where it has slid
 * off them, as the brush in use's opaque row did; and one let go on the pick side springs back to rest without
 * passing it, so no buttons show under a row at rest.
 */
class SwipeRevealTest {
    private val width = 400

    @Test
    fun theButtonsShowOnlyWhereTheRowHasSlidOff() {
        // at rest, slid right (to be picked), or less than half a pixel left: none
        assertNull(swipeButtonsFrom(swipeShownAt(0f, false), width))
        assertNull(swipeButtonsFrom(swipeShownAt(30f, false), width))
        assertNull(swipeButtonsFrom(swipeShownAt(-0.4f, false), width))
        assertNull(swipeButtonsFrom(swipeShownAt(Float.NaN, false), width))
        assertNull(swipeButtonsFrom(-50, 0))
        // slid left: from the row's right edge on, the row's name and stroke never over them
        for (slid in 1..width) {
            val from = swipeButtonsFrom(swipeShownAt(-slid.toFloat(), false), width)
            assertEquals(width - slid, from)
        }
        // opened (and its spring carrying it a little further): all of them
        assertEquals(0, swipeButtonsFrom(swipeShownAt(-width.toFloat(), false), width))
        assertEquals(0, swipeButtonsFrom(swipeShownAt(-width - 3.2f, false), width))
    }

    @Test
    fun aRowLetGoOnThePickSideSpringsBackWithoutShowingTheButtons() {
        // the library's settle, from the pick reach (72 points at 2.625 pixels a point) and from a short slide, every
        // millisecond of its 300
        val settle = Spring(0.3f, 0.8f, 0.2f)
        for (start in listOf(72f * 2.625f, 26f)) {
            var past = 0f
            for (ms in 0..300) {
                val at = start * (1f - settle.transform(ms / 300f))
                past = minOf(past, at)
                val slid = swipeShownAt(at, fromPick = true)
                assertTrue("from $start at $ms ms: drawn at $slid", slid >= 0)
                assertNull("from $start at $ms ms: buttons shown", swipeButtonsFrom(slid, width))
            }
            // (the spring does carry it past rest: before, the buttons showed whole under the row meanwhile)
            assertTrue("from $start: never past rest ($past)", past < 0f)
            assertEquals(0, swipeShownAt(start * (1f - settle.transform(1f)), fromPick = true))
        }
    }
}
