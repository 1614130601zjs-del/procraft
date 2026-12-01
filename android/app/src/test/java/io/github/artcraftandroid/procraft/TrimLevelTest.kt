package io.github.artcraftandroid.procraft

import org.junit.Assert.assertEquals
import org.junit.Test

class TrimLevelTest {
    /** The system's trim levels go in the log by number and name, an unknown one by its number. */
    @Test
    fun trimLevelsAreSaidByNumberAndName() {
        assertEquals("trim level 15 (running critical)", trimLevelSaid(15))
        assertEquals("trim level 80 (complete, in the background)", trimLevelSaid(80))
        assertEquals("trim level 7 (another level)", trimLevelSaid(7))
    }
}
