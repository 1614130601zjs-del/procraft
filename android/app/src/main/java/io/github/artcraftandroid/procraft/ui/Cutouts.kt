package io.github.artcraftandroid.procraft.ui

import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp

/**
 * The screen's cutouts (a camera's hole or notch) as the interface lies over them: rectangles in
 * its dp, from the window's top left, and how far each edge's band of them reaches in ([left],
 * [top], [right], [bottom]). The canvas runs under them, edge to edge; the bars and panels keep
 * their buttons out of them (see [below] and [beside]).
 */
@Immutable
data class Cutouts(
    val rects: List<Rect> = emptyList(),
    val left: Float = 0f,
    val top: Float = 0f,
    val right: Float = 0f,
    val bottom: Float = 0f,
) {
    /** Whether the screen has none (or the interface already keeps clear of them). */
    val none: Boolean get() = rects.isEmpty() && left == 0f && top == 0f && right == 0f && bottom == 0f

    /**
     * How far down what lies over [areas] (each a rectangle in the interface's dp, as it always is)
     * goes to clear the cutouts over any of them: to the lowest one's bottom, from the top of the
     * area it covers; 0 where none is over any.
     */
    fun below(areas: List<Rect>): Float =
        areas.maxOfOrNull { area -> rects.filter { it.overlaps(area) }.maxOfOrNull { it.bottom - area.top } ?: 0f }?.coerceAtLeast(0f) ?: 0f

    /**
     * How far in from the window's left edge ([fromLeft], else its right, the window [width] wide)
     * what stands against it, [reach] across, between [from] and [to] down, goes to clear the
     * cutouts beside it: past the furthest in of them; 0 where none is beside it.
     */
    fun beside(fromLeft: Boolean, width: Float, reach: Float, from: Float, to: Float): Float {
        val area = if (fromLeft) Rect(0f, from, reach, to) else Rect(width - reach, from, width, to)
        return rects.filter { it.overlaps(area) }.maxOfOrNull { if (fromLeft) it.right else width - it.left }?.coerceAtLeast(0f) ?: 0f
    }

    companion object {
        /** No cutouts: the interface takes the whole window as it is. */
        val NONE = Cutouts()

        /**
         * [rects] (window pixels: left, top, right, bottom, four to each) and the bands' insets (pixels) of a window
         * [width] by [height] pixels, at [density] (pixels a dp of the interface). Where the system tells the bands
         * but not the rectangles in them, each band is taken as one, its edge's whole length.
         */
        fun of(rects: List<IntArray>, left: Int, top: Int, right: Int, bottom: Int, width: Int, height: Int, density: Float): Cutouts {
            if (density <= 0f) return NONE
            val given = rects.filter { it.size == 4 && it[2] > it[0] && it[3] > it[1] }
            val pixels = given.ifEmpty {
                listOfNotNull(
                    intArrayOf(0, 0, left, height).takeIf { left > 0 },
                    intArrayOf(0, 0, width, top).takeIf { top > 0 },
                    intArrayOf(width - right, 0, width, height).takeIf { right > 0 },
                    intArrayOf(0, height - bottom, width, height).takeIf { bottom > 0 },
                )
            }
            val dp = pixels.map { Rect(it[0] / density, it[1] / density, it[2] / density, it[3] / density) }
            return Cutouts(dp, left / density, top / density, right / density, bottom / density)
        }
    }
}

/**
 * The screen's cutouts as the interface lies over them (see [Cutouts]), told again as the window's
 * insets change (turned, or another display); none while [keptClear] already keeps the interface
 * out of them (a plugin's switch), or where the system has none to tell (before Android 9).
 */
@Composable
fun rememberCutouts(keptClear: Clearance): Cutouts {
    val density = LocalDensity.current
    val insets = WindowInsets.displayCutout
    // (read here, so that a change of the insets composes this again)
    val ltr = LayoutDirection.Ltr
    val left = insets.getLeft(density, ltr)
    val top = insets.getTop(density)
    val right = insets.getRight(density, ltr)
    val bottom = insets.getBottom(density)
    val view = LocalView.current
    return remember(keptClear.none, left, top, right, bottom, density.density, view) {
        if (!keptClear.none || (left == 0 && top == 0 && right == 0 && bottom == 0)) {
            Cutouts.NONE
        } else {
            val rects = runCatching { androidx.core.view.ViewCompat.getRootWindowInsets(view)?.displayCutout?.boundingRects }.getOrNull().orEmpty()
            Cutouts.of(rects.map { intArrayOf(it.left, it.top, it.right, it.bottom) }, left, top, right, bottom, view.width, view.height, density.density)
        }
    }
}

/** How the canvas screen's bars keep clear of the cutouts (see [cutoutsClear]), in the interface's dp. */
@Immutable
data class CutoutsClear(
    /** How far down the top bar's buttons go: see [Pc.barDrop]. */
    val barDrop: Float = 0f,
    /** How far in from its edge the side bar stands: see [Pc.sideBarShift]. */
    val sideShift: Float = 0f,
    /** How far down the button that shows the interface again goes, while it is hidden. */
    val showButtonDrop: Float = 0f,
)

/**
 * How the canvas screen's bars keep clear of [cutouts] in a window [width] by [height] (the
 * interface's dp), the top bar at [barScale] of its size and the side bar at [sideScale]:
 * - the top bar's buttons, where they always are ([barInPlace]: not moved by Edit layout), go down
 *   below any cutout over either half of them (a notch between the halves, as on a wide tablet, is
 *   over none);
 * - the side bar, where it always is ([sideInPlace]) on the left ([sideOnLeft]) or the right, stands
 *   in from its edge past any cutout beside it anywhere it can be moved, under the top bar;
 * - the button in the top left that shows a hidden interface goes down below any cutout over it.
 */
fun cutoutsClear(
    cutouts: Cutouts,
    width: Float,
    height: Float,
    barScale: Float = 1f,
    sideScale: Float = 1f,
    barInPlace: Boolean = true,
    sideInPlace: Boolean = true,
    sideOnLeft: Boolean = true,
): CutoutsClear {
    if (cutouts.none || !(width > 0f && height > 0f)) return CutoutsClear()
    val bar = if (barScale > 0f) barScale else 1f
    // the halves as the bar lays them out (see topBarHalfLength), at the bar's size
    val barWidth = (width / bar).dp
    val end = (Pc.barFit(barWidth).margin - TopBarHalfEnd).value * bar
    val leftLength = topBarHalfLength(true, barWidth).value * bar
    val rightLength = topBarHalfLength(false, barWidth).value * bar
    val thick = Pc.BarHeight.value * bar
    val halves = listOf(Rect(end, 0f, end + leftLength, thick), Rect(width - end - rightLength, 0f, width - end, thick))
    val drop = if (barInPlace) cutouts.below(halves) else 0f
    val reach = Pc.SideBarWidth.value * (if (sideScale > 0f) sideScale else 1f)
    val shift = if (sideInPlace) cutouts.beside(sideOnLeft, width, reach, drop + thick, height) else 0f
    val show = cutouts.below(listOf(Rect(ShowButtonX, 0f, ShowButtonX + ShowButtonSide, ShowButtonSide)))
    return CutoutsClear(drop, shift, show)
}

/** Where the button that shows a hidden interface is: in from the left, and its side. */
private const val ShowButtonX = 20f
private const val ShowButtonSide = 44f

/** How tall the gallery's title row is. */
private const val GalleryRowHeight = 55f

/**
 * How far down the gallery's title row (and all under it) goes to clear [cutouts] over its title,
 * from the window's edge to [titleLeft] + [titleWidth], or over its buttons' capsule
 * ([capsuleLeft], [capsuleWidth] wide), in the interface's dp; 0 where none is over either.
 */
fun galleryHeaderDrop(cutouts: Cutouts, titleLeft: Float, titleWidth: Float, capsuleLeft: Float, capsuleWidth: Float): Float =
    cutouts.below(
        listOf(
            Rect(0f, 0f, titleLeft + titleWidth.coerceAtLeast(0f), GalleryRowHeight),
            Rect(capsuleLeft, 0f, capsuleLeft + capsuleWidth.coerceAtLeast(0f), GalleryRowHeight),
        ),
    )
