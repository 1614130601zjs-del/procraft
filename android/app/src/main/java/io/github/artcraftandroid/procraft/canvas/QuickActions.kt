package io.github.artcraftandroid.procraft.canvas

import androidx.compose.ui.geometry.Offset
import io.github.artcraftandroid.procraft.core.Adjustment
import io.github.artcraftandroid.procraft.core.QuickAction
import io.github.artcraftandroid.procraft.core.quickActionAdjustment
import io.github.artcraftandroid.procraft.core.quickActionLabel
import io.github.artcraftandroid.procraft.core.quickActionsListed
import io.github.artcraftandroid.procraft.core.quickAdjustmentsListed
import io.github.artcraftandroid.procraft.core.quickMenuSlots

// What a QuickMenu button can be set to: the actions, their names, the picker's order and how the
// buttons are kept are the core's (quick_menu.rs); what each does is the view model's.

private val labels: Map<QuickAction, String> by lazy { QuickAction.entries.associateWith { quickActionLabel(it) } }
private val defaults: List<QuickAction> by lazy { quickMenuSlots(null) }
private val listed: List<QuickAction?> by lazy { quickActionsListed() }
private val adjustmentsListed: List<QuickAction> by lazy { quickAdjustmentsListed() }

/** What its row in the picker says. */
val QuickAction.label: String get() = labels.getValue(this)

/** What its button in the menu says. */
val QuickAction.button: String get() = label

/** The adjustment it opens, if it is one of them. */
val QuickAction.adjustment: Adjustment? get() = quickActionAdjustment(this)

/** The buttons a QuickMenu starts with, clockwise from the top. */
val QuickAction.Companion.DEFAULTS: List<QuickAction> get() = defaults

/** The picker's rows: the actions by name (as written, capitals first), null for Adjustments. */
val QuickAction.Companion.LISTED: List<QuickAction?> get() = listed

/** The rows under Adjustments, by name. */
val QuickAction.Companion.ADJUSTMENTS_LISTED: List<QuickAction> get() = adjustmentsListed

/**
 * Where the QuickMenu's ring is drawn: its middle (window pixels) and the pixels a point takes,
 * kept while its buttons take aim. What the touch that opened the menu aims at is read against it.
 */
class QuickRing(val middle: Offset, val perPoint: Float) {
    /** Window point [at] in points from the ring's middle, as the ring is laid out (none for a ring of no size). */
    fun points(at: Offset): Offset? = perPoint.takeIf { it > 0f }?.let { k -> (at - middle) / k }

    /**
     * The button a touch at window point [at] aims at, the menu opened at window point [opened]
     * (the core's quick_menu_aim: once it has gone a little way from where it opened the menu, the
     * button it is on, else the one its way points to).
     */
    fun aim(at: Offset, opened: Offset): Int? {
        val a = points(at) ?: return null
        val from = points(opened) ?: return null
        return io.github.artcraftandroid.procraft.core.quickMenuAim(a.x, a.y, from.x, from.y)?.toInt()
    }
}

/** How long a QuickMenu button, or its middle, is held before what it opens shows (ms). */
val QUICK_HOLD_MS: Long by lazy { io.github.artcraftandroid.procraft.core.quickMenuHoldMs().toLong() }
