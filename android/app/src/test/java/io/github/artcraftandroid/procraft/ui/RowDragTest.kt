package io.github.artcraftandroid.procraft.ui

import androidx.compose.ui.geometry.Rect
import io.github.artcraftandroid.procraft.core.RowDrop
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.abs

/**
 * A row dragged down or up a long Layers panel, the list scrolling at its end (#452). The list is
 * laid out as Compose's lazy list lays it: the rows it shows where they belong, and the dragged
 * row, kept once it scrolls away, laid right beside the rows shown (not where it belongs).
 */
class RowDragTest {
    // 30 rows 69 high, 1 apart, in a list from window y 100, 700 high (ten rows show)
    private val pitch = 70f
    private val height = 69f
    private val top = 100f
    private val shown = 700f
    private val count = 30

    /** Row [i]'s top in the window, the list scrolled [s] down its rows, where it belongs. */
    private fun belongs(i: Int, s: Float) = top + i * pitch - s

    private fun visible(i: Int, s: Float) = belongs(i, s) + height > top && belongs(i, s) < top + shown

    /** Row [i]'s top as the list lays it, [pinned] being kept while scrolled away. */
    private fun laid(i: Int, s: Float, pinned: Int): Float? {
        if (visible(i, s)) return belongs(i, s)
        if (i != pinned) return null
        val first = (0 until count).first { visible(it, s) }
        val last = (0 until count).last { visible(it, s) }
        return if (i < first) belongs(first, s) - pitch else belongs(last, s) + pitch
    }

    private fun rect(t: Float) = Rect(0f, t, 360f, t + height)

    /** The rows the panel knows where they are laid, [pinned] among them. */
    private fun rows(s: Float, pinned: Int): Map<ULong, Rect> =
        (0 until count).mapNotNull { i -> laid(i, s, pinned)?.let { i.toULong() to rect(it) } }.toMap()

    @Test
    fun aRowDraggedDownPastTheEndStaysUnderTheFingerWhileTheListScrolls() {
        val held = 0
        var drag = RowDrag(held.toULong(), mapOf(held.toULong() to rect(belongs(held, 0f))))
        // the finger takes it down near the list's end, then holds still as the list scrolls 15 rows
        drag = drag.movedBy(600f)
        val finger = belongs(held, 0f) + height / 2 + 600f
        var worst = 0f
        var worstBefore = 0f
        var scrolled = 0f
        while (scrolled < 15 * pitch) {
            scrolled += 7f
            drag = drag.scrolledBy(7f)
            val laidTop = laid(held, scrolled, held)!!
            // drawn where the shift puts it, its middle under the finger
            val drawn = laidTop + drag.shift(held.toULong(), laidTop) + height / 2
            worst = maxOf(worst, abs(drawn - finger), abs(drag.middle() - finger))
            // as it went before: where the list lays it, moved by the finger and the scroll
            worstBefore = maxOf(worstBefore, abs(laidTop + height / 2 + drag.moved + drag.scrolled - finger))
        }
        assertTrue("under the finger throughout, off by $worst px", worst < 0.01f)
        // (before: it ran ahead of the finger a row for every row scrolled past, the list
        // scrolling on by itself as it went: 13 rows by the end)
        assertTrue("the old reckoning ran $worstBefore px off", worstBefore > 12 * pitch)
    }

    @Test
    fun aRowDraggedUpPastTheTopStaysUnderTheFingerWhileTheListScrolls() {
        val held = count - 1
        val start = 20 * pitch
        var drag = RowDrag(held.toULong(), mapOf(held.toULong() to rect(belongs(held, start))))
        drag = drag.movedBy(-560f)
        val finger = belongs(held, start) + height / 2 - 560f
        var worst = 0f
        var scrolled = 0f
        while (scrolled > -start) {
            scrolled -= 7f
            drag = drag.scrolledBy(-7f)
            val laidTop = laid(held, start + scrolled, held)!!
            val drawn = laidTop + drag.shift(held.toULong(), laidTop) + height / 2
            worst = maxOf(worst, abs(drawn - finger), abs(drag.middle() - finger))
        }
        assertTrue("under the finger throughout, off by $worst px", worst < 0.01f)
    }

    @Test
    fun scrolledAwayItsOwnPlaceIsWhereItBelongsSoTheRightRowsMakeWay() {
        val held = 0
        var drag = RowDrag(held.toULong(), mapOf(held.toULong() to rect(belongs(held, 0f))))
        // scrolled 12 rows: rows 12 to 21 show; the finger over row 18's upper half
        val s = 12 * pitch
        drag = drag.scrolledBy(s)
        drag = drag.movedBy(belongs(18, s) + 10f - drag.middle())
        val laidRows = rows(s, held)
        val now = drag.rowsNow(laidRows)
        assertEquals("its own place, scrolled away above", belongs(held, s), now.getValue(held.toULong()).top, 0.01f)
        assertTrue("the list laid it just above the rows shown", laidRows.getValue(held.toULong()).top > now.getValue(held.toULong()).top + 10 * pitch)
        // let go above 18: the rows shown between its place and there (12 to 17) go up into the room it left
        val aside = (12 until 22).map { makingWay(it.toULong(), setOf(held.toULong()), RowDrop.Above(18uL), now, 1f) }
        assertEquals(List(6) { -pitch } + List(4) { 0f }, aside)
        // the finger over the row it is held over, not rows further on
        assertTrue(drag.middle() >= laidRows.getValue(18uL).top && drag.middle() < laidRows.getValue(18uL).bottom)
    }

    @Test
    fun rowsThatGoWithItKeepTheirPlaceBesideIt() {
        // a group (row 3) dragged with its two layers (rows 4 and 5); row 5 wasn't laid out as the drag began
        val starts = mapOf(3uL to rect(belongs(3, 0f)), 4uL to rect(belongs(4, 0f)))
        val drag = RowDrag(3uL, starts).movedBy(100f).scrolledBy(35f)
        assertEquals(belongs(4, 0f) + 100f, belongs(4, 35f) + drag.shift(4uL, belongs(4, 35f)), 0.01f)
        // laid where it belongs, it goes with the finger as the list scrolled
        assertEquals(belongs(5, 0f) + 100f, belongs(5, 35f) + drag.shift(5uL, belongs(5, 35f)), 0.01f)
        assertEquals(belongs(3, 0f) + height / 2 + 100f, drag.middle(), 0.01f)
        assertEquals(belongs(3, 0f) + 100f, drag.corner()!!.y, 0.01f)
    }
}
