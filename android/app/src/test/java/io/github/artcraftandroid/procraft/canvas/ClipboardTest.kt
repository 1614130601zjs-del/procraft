package io.github.artcraftandroid.procraft.canvas

import org.junit.Assert.assertEquals
import org.junit.Test

class ClipboardTest {
    @Test
    fun anotherAppsPictureCopiedAfterTheCopyHereIsPasted() {
        assertEquals(true, pastesSystemPicture(false, systemAt = 2_000, ownCopy = true, ownAt = 1_000, ownPutAt = 1_005))
        // nothing copied here: whatever picture the system holds
        assertEquals(true, pastesSystemPicture(false, systemAt = 10, ownCopy = false, ownAt = 0, ownPutAt = null))
    }

    @Test
    fun theCopyHereIsPastedOverWhatCameBeforeIt() {
        assertEquals(false, pastesSystemPicture(false, systemAt = 900, ownCopy = true, ownAt = 1_000, ownPutAt = null))
        // its own picture there
        assertEquals(false, pastesSystemPicture(true, systemAt = 2_000, ownCopy = true, ownAt = 1_000, ownPutAt = 1_005))
    }

    @Test
    fun aSystemThatPutsItsOwnCopyInPlaceOfOursStillPastesOurs() {
        // put there after the copy was made, with a picture of the system's own: the time it gave
        // ours tells it is ours
        assertEquals(false, pastesSystemPicture(false, systemAt = 1_005, ownCopy = true, ownAt = 1_000, ownPutAt = 1_005))
    }

    @Test
    fun aCopyTheSystemRefusedIsStillPastedOverAnOlderPicture() {
        // the picture another app put there before, still there: the copy here is newer
        assertEquals(false, pastesSystemPicture(false, systemAt = 500, ownCopy = true, ownAt = 1_000, ownPutAt = null))
        // an earlier copy of ours went there, this one didn't
        assertEquals(false, pastesSystemPicture(false, systemAt = 800, ownCopy = true, ownAt = 1_000, ownPutAt = 800))
    }

    @Test
    fun theClipboardRowKnowsTheCopyMadeHereByWhenItWentThere() {
        assertEquals(true, clipIsOwnCopy(systemAt = 1_005, ownPutAt = 1_005))
        // another app's put there since, or nothing of ours ever went there
        assertEquals(false, clipIsOwnCopy(systemAt = 2_000, ownPutAt = 1_005))
        assertEquals(false, clipIsOwnCopy(systemAt = 1_005, ownPutAt = null))
    }

    @Test
    fun aBigPictureComesInHalvedUntilItFits() {
        assertEquals(1, halvingsToFit(4096, 3000, 4096))
        assertEquals(1, halvingsToFit(1, 1, 4096))
        assertEquals(2, halvingsToFit(4097, 100, 4096))
        assertEquals(2, halvingsToFit(100, 8192, 4096))
        assertEquals(4, halvingsToFit(16385, 16385, 4096))
        // a picture with no size never loops for long
        assertEquals(1, halvingsToFit(0, 0, 4096))
        assertEquals(1 shl 20, halvingsToFit(Int.MAX_VALUE, 1, 0))
    }

    @Test
    @Suppress("InlinedApi")
    fun aPictureCutOrCopiedHereGoesOnTheClipboardMarkedSensitive() {
        // the key the system and keyboards read (named from Android 13; the same key before it)
        assertEquals(android.content.ClipDescription.EXTRA_IS_SENSITIVE, CLIP_IS_SENSITIVE)
        assertEquals(mapOf("android.content.extra.IS_SENSITIVE" to true), PICTURE_CLIP_EXTRAS)
    }
}
