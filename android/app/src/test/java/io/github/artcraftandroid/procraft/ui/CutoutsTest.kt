package io.github.artcraftandroid.procraft.ui

import androidx.compose.ui.geometry.Rect
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * #468: the bars keep their buttons out of a screen's cutouts (a camera's hole or notch) while the
 * canvas runs under them, edge to edge; where none lies over a button nothing moves.
 */
class CutoutsTest {
    /** A Galaxy S24's hole as the window has it upright (1080 x 2340 at 3 pixels a dp): top centre. */
    private val upright = Cutouts.of(listOf(intArrayOf(507, 30, 573, 96)), 0, 102, 0, 0, 1080, 2340, 3f)

    /** The same phone turned on its side, the hole at the left edge's middle. */
    private val onItsSide = Cutouts.of(listOf(intArrayOf(30, 507, 96, 573)), 102, 0, 0, 0, 2340, 1080, 3f)

    @Test
    fun anUprightPhonesHoleSendsTheTopBarsButtonsBelowIt() {
        val clear = cutoutsClear(upright, 360f, 780f)
        // the hole's bottom: 96 pixels, 32 dp
        assertEquals(32f, clear.barDrop, 1e-3f)
        // nothing beside the side bar
        assertEquals(0f, clear.sideShift, 0f)
        // the halves where the bar lays them out lie under the hole's band no more
        val halves = listOf(Rect(0f, clear.barDrop, 180f, clear.barDrop + Pc.BarHeight.value), Rect(180f, clear.barDrop, 360f, clear.barDrop + Pc.BarHeight.value))
        assertEquals(0f, upright.below(halves), 0f)
    }

    @Test
    fun aHoleBesideTheSideBarMovesItInFromTheEdgeOnItsSideOnly() {
        val clear = cutoutsClear(onItsSide, 780f, 360f)
        // past the hole's right side: 96 pixels, 32 dp in
        assertEquals(32f, clear.sideShift, 1e-3f)
        assertEquals(0f, clear.barDrop, 0f)
        // the side bar on the right (right-handed): the hole is beside nothing
        assertEquals(0f, cutoutsClear(onItsSide, 780f, 360f, sideOnLeft = false).sideShift, 0f)
        // turned the other way, the hole on the right edge, beside a right-handed side bar
        val otherWay = Cutouts.of(listOf(intArrayOf(2244, 507, 2310, 573)), 0, 0, 102, 0, 2340, 1080, 3f)
        assertEquals(32f, cutoutsClear(otherWay, 780f, 360f, sideOnLeft = false).sideShift, 1e-3f)
        assertEquals(0f, cutoutsClear(otherWay, 780f, 360f).sideShift, 0f)
    }

    @Test
    fun aNotchBetweenAWideTabletsHalvesMovesNothing() {
        // a wide tablet's notch at the top's middle, landscape: the bar's halves are at its ends
        val notch = Cutouts(listOf(Rect(700f, 0f, 780f, 25f)), top = 25f)
        val clear = cutoutsClear(notch, 1480f, 924f)
        assertEquals(CutoutsClear(), clear)
        // upright, the notch at its left edge's middle, beside the side bar
        val upright = Cutouts(listOf(Rect(0f, 700f, 25f, 780f)), left = 25f)
        assertEquals(25f, cutoutsClear(upright, 924f, 1480f).sideShift, 0f)
        assertEquals(0f, cutoutsClear(upright, 924f, 1480f).barDrop, 0f)
    }

    @Test
    fun withoutCutoutsAllIsWhereItWas() {
        assertEquals(CutoutsClear(), cutoutsClear(Cutouts.NONE, 1280f, 800f))
        assertEquals(CutoutsClear(), cutoutsClear(Cutouts.of(emptyList(), 0, 0, 0, 0, 2560, 1600, 2f), 1280f, 800f))
        assertTrue(Cutouts.NONE.none)
    }

    @Test
    fun barsMovedByEditLayoutStayWhereTheyWereLeft() {
        assertEquals(0f, cutoutsClear(upright, 360f, 780f, barInPlace = false).barDrop, 0f)
        assertEquals(0f, cutoutsClear(onItsSide, 780f, 360f, sideInPlace = false).sideShift, 0f)
    }

    @Test
    fun aCornerHoleSendsTheButtonThatShowsTheInterfaceBelowIt() {
        // a hole at the top left corner (as a Galaxy S10's on the other side): over the show button
        val corner = Cutouts(listOf(Rect(24f, 6f, 48f, 30f)), top = 34f)
        val clear = cutoutsClear(corner, 360f, 780f)
        assertEquals(30f, clear.showButtonDrop, 0f)
        assertEquals(30f, clear.barDrop, 0f)
        // the upright phone's hole at the top's middle: the show button is clear of it
        assertEquals(0f, cutoutsClear(upright, 360f, 780f).showButtonDrop, 0f)
    }

    @Test
    fun aBandToldWithoutItsRectanglesIsKeptClearOfWhole() {
        // (before Android 9's rectangles, or a system that tells only the bands)
        val band = Cutouts.of(emptyList(), 0, 90, 0, 0, 1080, 2340, 3f)
        assertEquals(30f, cutoutsClear(band, 360f, 780f).barDrop, 1e-3f)
        val side = Cutouts.of(emptyList(), 90, 0, 0, 0, 2340, 1080, 3f)
        assertEquals(30f, cutoutsClear(side, 780f, 360f).sideShift, 1e-3f)
    }

    @Test
    fun theTopBarAtThePartsSizeAPluginGivesStillClearsTheHole() {
        // the top bar shown half again as big: its halves reach the hole all the same
        val clear = cutoutsClear(upright, 360f, 780f, barScale = 1.5f, sideScale = 1.5f)
        assertEquals(32f, clear.barDrop, 1e-3f)
        // the side bar at that size beside a hole a little further in
        val further = Cutouts(listOf(Rect(60f, 160f, 70f, 200f)), left = 75f)
        assertEquals(0f, cutoutsClear(further, 780f, 360f).sideShift, 0f)
        assertEquals(70f, cutoutsClear(further, 780f, 360f, sideScale = 1.5f).sideShift, 0f)
    }

    @Test
    fun theGallerysTitleRowGoesBelowAHoleOverItsTitleOrButtonsOnly() {
        // upright: the title reaches past the middle, under the hole
        assertEquals(32f, galleryHeaderDrop(upright, 32f, 160f, 250f, 90f), 1e-3f)
        // the capsule under it instead
        assertEquals(32f, galleryHeaderDrop(upright, 32f, 100f, 170f, 170f), 1e-3f)
        // a wide tablet's notch between the title and the capsule
        val notch = Cutouts(listOf(Rect(700f, 0f, 780f, 25f)), top = 25f)
        assertEquals(0f, galleryHeaderDrop(notch, 32f, 160f, 1000f, 460f), 0f)
    }
}
