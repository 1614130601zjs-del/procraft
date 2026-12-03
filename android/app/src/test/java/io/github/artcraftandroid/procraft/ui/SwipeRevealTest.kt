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

/**
 * Discord (a layer's swipe): its row swiped left shows Lock, Duplicate and Delete only where it has slid off them,
 * sliding in from the right (Delete showed at once through its clear row), and a slight swipe opens (or shuts) it all.
 */
class LayerSwipeTest {
    private val width = 360
    private val reach = 3 * 82f * 2.625f + 2 * 2f * 2.625f + 6f * 2.625f

    @Test
    fun aLayersButtonsShowOnlyWhereItsRowHasSlidAndDeleteNotFirst() {
        // slid 20 pixels: only the last 20 of the row show buttons, Delete's right end, not all of it
        assertEquals(width - 20, swipeButtonsFrom(swipeShownAt(-20f, false), width))
        assertNull(swipeButtonsFrom(swipeShownAt(0f, false), width))
    }

    /**
     * #497: a row that isn't the current one (its row clear, there a hidden layer's) swiped part way showed Lock and
     * Duplicate whole under it, its blend letter and visibility box drawn over them (the current row's opaque blue hid
     * them). On the tablet of the issue's capture (1.96 pixels a point, the row 715 across, slid 229 left), at every
     * pixel of the slide the buttons show only past the row's right edge, so the box (8 points in from that edge, the
     * letter left of it) is never over one.
     */
    @Test
    fun aClearRowSwipedPartWayNeverHasItsLetterAndBoxOverAButton() {
        val (density, width) = 1.96f to 715
        val reach = (3 * 82 + 2 * 2 + 6) * density
        val boxEnd = width - 8f * density
        for (slid in 1..reach.toInt()) {
            val from = swipeButtonsFrom(swipeShownAt(-slid.toFloat(), false), width)
            assertTrue("slid $slid: no buttons", from != null)
            assertTrue("slid $slid: buttons from $from, under the row", from!! >= width - slid)
            assertTrue("slid $slid: the box over a button", boxEnd - slid < from)
        }
        // as captured: nothing of Lock (6 points past the open row's right edge, 82 across) shows
        val lockEnd = width - reach + (6 + 82) * density
        assertTrue(swipeButtonsFrom(swipeShownAt(-229f, false), width)!! > lockEnd)
    }

    @Test
    fun aSwipeIsTheFingersWholeWayInPoints() {
        // at 2.625 pixels a point with an 8-point slop: a row slid 35 pixels left went 21.3 points, the slop's
        // 21 pixels added back (the core opens it past 21); one open slid 10 back, 11.8 points back
        val (density, slop) = 2.625f to 8f * 2.625f
        assertEquals(-56f / density, layerSwipeMoved(-35f, 0f, slop, density), 1e-4f)
        assertEquals(31f / density, layerSwipeMoved(-reach + 10f, -reach, slop, density), 1e-4f)
        assertTrue(layerSwipeMoved(-reach - 3f, -reach, slop, density) < 0f)
    }
}
