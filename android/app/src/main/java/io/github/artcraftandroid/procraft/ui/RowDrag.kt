package io.github.artcraftandroid.procraft.ui

import androidx.compose.ui.geometry.Rect

/**
 * A row held and dragged in the Layers panel, followed by the finger rather than by where the list
 * lays the row out. Once a dragged row scrolls out of the list (the list scrolling at its ends) the
 * list keeps it, but lays it next to the rows it shows rather than where it belongs, so where it is
 * laid then says nothing of where the finger is: going by it, the row ran ahead of the finger, the
 * list scrolled on by itself, and the row couldn't be put where it was meant to go (#452).
 *
 * [id] is the row the finger holds; [starts] where it and the rows that go with it (its mask, a
 * group's layers) were in the window as the drag began; [moved] how far the finger has gone down
 * since, and [scrolled] how far the list has scrolled its rows up under it.
 */
internal data class RowDrag(val id: ULong, val starts: Map<ULong, Rect>, val moved: Float = 0f, val scrolled: Float = 0f) {
    /** The held row's middle, under the finger, in the window: where a drop is placed. */
    fun middle(): Float = (starts[id]?.center?.y ?: 0f) + moved

    /** The held row's corner where it is drawn, under the finger, in the window. */
    fun corner(): androidx.compose.ui.geometry.Offset? = starts[id]?.let { androidx.compose.ui.geometry.Offset(it.left, it.top + moved) }

    /**
     * How far row [row] (one of those dragged) is drawn below where the list lays it, its top at
     * [laidTop] in the window, so that it stays with the finger wherever the list lays it. A row
     * that wasn't laid out as the drag began goes with the finger from where the list lays it.
     */
    fun shift(row: ULong, laidTop: Float): Float = starts[row]?.let { it.top + moved - laidTop } ?: (moved + scrolled)

    /** The dragged rows' own places in the list now, scrolled with it: let go over them, they stay. */
    fun ownNow(): Map<ULong, Rect> = starts.mapValues { (_, r) -> r.translate(0f, -scrolled) }

    /**
     * The panel's rows as a drop is placed by: the others where the list lays them ([laid]), the
     * dragged ones where their own places are now (never where the list lays them while they are
     * scrolled away).
     */
    fun rowsNow(laid: Map<ULong, Rect>): Map<ULong, Rect> = laid.filterKeys { it !in starts } + ownNow()

    /** The finger moved [dy] down. */
    fun movedBy(dy: Float) = copy(moved = moved + dy)

    /** The list scrolled its rows [dy] up under the finger. */
    fun scrolledBy(dy: Float) = copy(scrolled = scrolled + dy)
}
