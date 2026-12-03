package io.github.artcraftandroid.procraft.canvas

import io.github.artcraftandroid.procraft.canvas.TextRenderer.Style
import org.junit.Assert.assertEquals
import org.junit.Test

/** The style sheet's lookups of a style never fail, whatever name it asks for (#491). */
class TextStyleLookupTest {
    /** The core's styles, as it gives them with their weights. */
    private val core = listOf(
        Style("Thin", 100, false), Style("Thin Italic", 100, true),
        Style("Light", 300, false), Style("Light Italic", 300, true),
        Style("Regular", 400, false), Style("Italic", 400, true),
        Style("Medium", 500, false), Style("Medium Italic", 500, true),
        Style("Bold", 700, false), Style("Bold Italic", 700, true),
        Style("Black", 900, false), Style("Black Italic", 900, true),
    )

    @Test
    fun aStyleTheListHasIsFoundByItsName() {
        for (s in core) assertEquals(s.name, styleNamed(core, s.name).name)
    }

    @Test
    fun aNameTheListHasntIsTheUprightRegularStyleNotACrash() {
        // a build of the app with its words changed asked for a "Regular" under another name
        // (the report's app showed its labels in Chinese), and an artwork's style may be anyone's
        for (name in listOf("常规", "", "regular", "Book", "Bold Oblique")) {
            assertEquals(name, "Regular", styleNamed(core, name).name)
        }
    }

    @Test
    fun theRegularAndMediumStylesAreFoundByWeightNotByName() {
        assertEquals("Regular", uprightStyle(core, 400).name)
        assertEquals("Medium", uprightStyle(core, 500).name)
        // the names changed (translated), the weights still find them
        val renamed = core.map { Style("x" + it.name.hashCode(), it.weight, it.italic) }
        assertEquals(core[4].name.hashCode().let { "x$it" }, uprightStyle(renamed, 400).name)
        // none of that weight: the nearest upright one; none upright: the nearest at all
        assertEquals("Light", uprightStyle(core.filter { it.weight != 400 && it.weight != 500 }, 380).name)
        assertEquals("Italic", uprightStyle(core.filter { it.italic }, 400).name)
    }

    @Test
    fun noStylesAtAllStillGiveOne() {
        assertEquals(400, styleNamed(emptyList(), "Regular").weight)
        assertEquals(500, uprightStyle(emptyList(), 500).weight)
    }
}
