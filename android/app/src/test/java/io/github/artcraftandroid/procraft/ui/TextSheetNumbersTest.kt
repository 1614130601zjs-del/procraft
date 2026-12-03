package io.github.artcraftandroid.procraft.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The text editor's numbers and pictures: what isn't a number or doesn't add up is passed over, never a crash. */
class TextSheetNumbersTest {
    @Test
    fun pointsShownRoundOrAreNoughtWhenNotANumber() {
        assertEquals(12, wholePoints(11.6f))
        assertEquals(-3, wholePoints(-3.2f))
        // Float.roundToInt() throws for these
        assertEquals(0, wholePoints(Float.NaN))
        assertEquals(0, wholePoints(Float.POSITIVE_INFINITY))
    }

    @Test
    fun aRingPictureIsABitmapOnlyWhenItsPixelsAddUp() {
        assertTrue(picturePixelsFit(3, 2, 24))
        assertFalse(picturePixelsFit(3, 2, 20))
        assertFalse(picturePixelsFit(0, 2, 0))
        // wider than a bitmap can be (a width the core counts as unsigned, past Int's)
        assertFalse(picturePixelsFit(3_000_000_000L, 1, 12))
        // a product that would overflow doesn't pass
        assertFalse(picturePixelsFit(Int.MAX_VALUE.toLong(), Int.MAX_VALUE.toLong(), 4))
    }
}
