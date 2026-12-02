package io.github.artcraftandroid.procraft.canvas

import android.content.Context
import android.os.Build
import android.provider.Settings
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import io.github.artcraftandroid.procraft.core.PointerKind
import io.github.artcraftandroid.procraft.core.QuickAction
import io.github.artcraftandroid.procraft.core.TouchSettings

/** The key Huawei's M-Pencil gives for a double-tap, twice over for each one. */
internal const val PEN_DOUBLE_TAP_KEY = 718

/** Presses of that key closer than this (ms) are one double-tap given twice. */
private const val DOUBLE_TAP_GIVEN_TWICE_MS = 300L

/**
 * Android's own keys for a pen's first and second button (Android 14's `KEYCODE_STYLUS_BUTTON_PRIMARY`
 * and `_SECONDARY`), and its third and its tail's. Android's own system keeps them, giving apps the
 * buttons in the pen's motion events alone; a tablet's own system may hand them on.
 */
internal const val STYLUS_PRIMARY_KEY = 308
internal const val STYLUS_SECONDARY_KEY = 309
private const val STYLUS_TERTIARY_KEY = 310
private const val STYLUS_TAIL_KEY = 311

/** The keys a pen's buttons may come as, which the log asks its device about. */
internal val PEN_BUTTON_KEYS = intArrayOf(
    STYLUS_PRIMARY_KEY,
    STYLUS_SECONDARY_KEY,
    STYLUS_TERTIARY_KEY,
    STYLUS_TAIL_KEY,
    KeyEvent.KEYCODE_PAGE_UP,
    KeyEvent.KEYCODE_PAGE_DOWN,
)

/** A key this soon (ms) after the pen's last event came with the pen near: it may be its button's. */
internal const val PEN_NEAR_MS = 2_000L

/** What a pen's button that comes as a key did: pressed, let go, or (a double-tap's key) tapped, never held. */
enum class PenKeyAction { PRESSED, LET_GO, DOUBLE_TAPPED }

/**
 * A pen's first side button, as a motion event's button state has it: Android's own bit, or the
 * mouse's right button, which older pens' drivers give it as (Android did before it had its own).
 */
internal const val PEN_FIRST = MotionEvent.BUTTON_STYLUS_PRIMARY or MotionEvent.BUTTON_SECONDARY

/** Its second, the same way: Android's own bit, or the mouse's middle button. */
internal const val PEN_SECOND = MotionEvent.BUTTON_STYLUS_SECONDARY or MotionEvent.BUTTON_TERTIARY

/** A pen's two side buttons, as a motion event's button state has them. */
internal const val PEN_BUTTONS = PEN_FIRST or PEN_SECOND

/** The pen's first and second side button, as [PenButtons] tells them: each whichever bit it came as. */
internal const val FIRST_BUTTON = 1
internal const val SECOND_BUTTON = 2

/** Which of the pen's side buttons ([FIRST_BUTTON], [SECOND_BUTTON]) [buttonState] has held. */
internal fun penButtonsIn(buttonState: Int): Int =
    (if (buttonState and PEN_FIRST != 0) FIRST_BUTTON else 0) or (if (buttonState and PEN_SECOND != 0) SECOND_BUTTON else 0)

/**
 * Whether a pointer of [toolType] from [source] is a pen's (its tip or its eraser end), from a pen
 * tablet that gives its pen as a finger or not ([penTablet]): see [pointerKind].
 */
internal fun isPen(toolType: Int, source: Int, penTablet: Boolean = false) =
    pointerKind(toolType, source, penTablet = penTablet).let { it == PointerKind.STYLUS || it == PointerKind.STYLUS_ERASER }

/** Whether pointer [index] of [e] is a pen's (see [isPen]), its device a pen tablet or not ([PenTablets]). */
internal fun isPenOf(e: MotionEvent, index: Int) = isPen(e.getToolType(index), e.source, PenTablets.of(e.deviceId))

/**
 * USB pen tablets and pen displays whose pen comes to Android as a finger (a touchscreen's contact,
 * its pressure kept), by their vendor's USB id: Huion and its Gaomon (0x256c), and UGEE and its
 * XP-Pen (0x28bd).
 */
private val PEN_TABLET_VENDORS = setOf(0x256c, 0x28bd)

/** The same, by the words their devices are named with ("HUION Huion Tablet_H640P", "UGTABLET 6 inch PenTablet"). */
private val PEN_TABLET_NAME = Regex("""huion|gaomon|ugee|ugtablet|ugpen|xp-?pen|hanvon""", RegexOption.IGNORE_CASE)

/** A pen display's own touchscreen comes as a device of its own, named so: its fingers stay fingers. */
private val TOUCH_NAME = Regex("""touch""", RegexOption.IGNORE_CASE)

/**
 * Whether an input device of USB vendor [vendorId] called [name] is a pen tablet that gives its pen
 * as a finger: plugged in, not [builtIn] (a pen tablet maker's own Android tablet keeps its
 * fingers), by the vendor or the words in its name ([PEN_TABLET_VENDORS], [PEN_TABLET_NAME]), and
 * not a pen display's own touchscreen ([TOUCH_NAME]). Its fingers are then its pen's tip (see
 * [pointerKind]): such a tablet has no fingers of its own, and a pen read as a finger paints with
 * a finger's settings and no pressure, or not at all with painting by finger off.
 */
internal fun penTabletDevice(vendorId: Int, name: String, builtIn: Boolean = false): Boolean =
    !builtIn && (vendorId in PEN_TABLET_VENDORS || PEN_TABLET_NAME.containsMatchIn(name)) && !TOUCH_NAME.containsMatchIn(name)

/** Which input devices are pen tablets giving their pen as a finger ([penTabletDevice]), asked once a device. */
internal object PenTablets {
    private val known = java.util.concurrent.ConcurrentHashMap<Int, Boolean>()

    /** Whether device [deviceId] is one (false for one the system no longer has). */
    fun of(deviceId: Int): Boolean = known.getOrPut(deviceId) {
        InputDevice.getDevice(deviceId)?.let {
            // (built in or plugged in is told from Android 10 on)
            val builtIn = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && !it.isExternal
            penTabletDevice(it.vendorId, it.name.orEmpty(), builtIn)
        } ?: false
    }
}

/** Whether an event's [source] says it came from a pen (a Bluetooth pen's says so too). */
private fun fromStylus(source: Int) = source and InputDevice.SOURCE_STYLUS == InputDevice.SOURCE_STYLUS

/**
 * A touchpad's gestures, as an event's classification says (Android 14's
 * `CLASSIFICATION_TWO_FINGER_SWIPE`, `CLASSIFICATION_MULTI_FINGER_SWIPE` and `CLASSIFICATION_PINCH`):
 * fingers on the pad moving the view, not the pointer.
 */
private val TOUCHPAD_GESTURES = setOf(3, 4, 5)

/**
 * What a pointer is to the canvas, by its [toolType], the [source] its event came from and the
 * event's [classification] (0 where the system has none): a pen's tip or eraser end, or a pointer
 * whose driver doesn't say what it is (an unknown tool type) in an event from a pen; a finger or an
 * unknown tool from a pen tablet that gives its pen so ([penTablet], see [penTabletDevice]) is its
 * pen's tip too; a mouse, or a touchpad moving the pointer (Android gives that one a finger's tool
 * type), which does what a touch is set to do, with no pressure, and is never taken for a hand
 * resting by the pen; else a finger. A touchpad's own swipes and pinches stay fingers'.
 */
internal fun pointerKind(toolType: Int, source: Int, classification: Int = 0, penTablet: Boolean = false): PointerKind = when {
    toolType == MotionEvent.TOOL_TYPE_STYLUS -> PointerKind.STYLUS
    toolType == MotionEvent.TOOL_TYPE_ERASER -> PointerKind.STYLUS_ERASER
    toolType == MotionEvent.TOOL_TYPE_MOUSE -> PointerKind.MOUSE
    toolType == MotionEvent.TOOL_TYPE_UNKNOWN && fromStylus(source) -> PointerKind.STYLUS
    penTablet && (toolType == MotionEvent.TOOL_TYPE_FINGER || toolType == MotionEvent.TOOL_TYPE_UNKNOWN) -> PointerKind.STYLUS
    source and InputDevice.SOURCE_MOUSE == InputDevice.SOURCE_MOUSE && classification !in TOUCHPAD_GESTURES -> PointerKind.MOUSE
    else -> PointerKind.FINGER
}

/** A palm's tool type, as a touchscreen that tells a palm from a finger gives it (Android keeps its own name for it hidden). */
internal const val TOOL_TYPE_PALM = 5

/** A finger's contact this far across (mm) or more is a palm: a fingertip is 8 to 15, a flat thumb under 20. */
internal const val PALM_MM = 25f

/**
 * Whether a contact is a hand resting on the screen, never handed to the shared touches (and taken
 * back from them if it becomes one): one its screen says is a palm ([toolType]), whatever painting
 * with a finger is set to, or a finger's ([kind]) [touchMajor] pixels across, [PALM_MM] or more on
 * a screen of [xdpi] pixels an inch (a screen that says nothing of a touch's size, 0, gives none).
 * A pen's or a mouse's never is.
 */
internal fun palmContact(toolType: Int, kind: PointerKind, touchMajor: Float, xdpi: Float): Boolean = when {
    toolType == TOOL_TYPE_PALM -> true
    kind != PointerKind.FINGER -> false
    xdpi <= 0f || !touchMajor.isFinite() -> false
    else -> touchMajor / xdpi * 25.4f >= PALM_MM
}

/** What pointer [index] of [e] is to the canvas (see [pointerKind]), its device a pen tablet or not ([PenTablets]). */
internal fun pointerKindOf(e: MotionEvent, index: Int): PointerKind = pointerKind(
    e.getToolType(index),
    e.source,
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) e.classification else 0,
    PenTablets.of(e.deviceId),
)

/**
 * [settings] as the tablet takes them: a mouse, or a touchpad moving the pointer, does what a finger
 * is set to do. With painting with a finger off it paints nothing (a drag does what a finger's
 * does), and on a model it turns the model; it still has no pressure and is never taken for a hand
 * resting by the pen. The pen's buttons do what Pen buttons set them to ([penButtons], the first
 * and the second; null, what Gesture controls say), or run a plugin's action ([penPlugins], its key;
 * null for none) before that.
 */
internal fun tabletTouchSettings(
    settings: TouchSettings,
    penButtons: List<QuickAction?> = emptyList(),
    penPlugins: List<String?> = emptyList(),
): TouchSettings = settings.copy(
    pointerFollowsTouch = true,
    penButtonDoes = penButtons.getOrNull(0),
    penSecondButtonDoes = penButtons.getOrNull(1),
    penButtonRuns = penPlugins.getOrNull(0),
    penSecondButtonRuns = penPlugins.getOrNull(1),
)

/**
 * Whether a mouse's press with [buttonState] held paints: its primary button's does (and a press
 * that says of no button, as a touchpad's tap may), its others' do nothing on the canvas.
 */
internal fun mousePressPaints(buttonState: Int): Boolean = buttonState == 0 || buttonState and MotionEvent.BUTTON_PRIMARY != 0

/**
 * The pen's side buttons as its events say they are held, from one event to the next, and as its
 * keys say (a button that comes as a key: [key]).
 */
internal class PenButtons {
    /** As the motion events say. */
    private var held = 0

    /** As the keys say: the motion events may leave these out. */
    private var keyHeld = 0

    /** The pen's touch events have shown a button held: its driver puts them in, so one missing as it lifts was let go. */
    private var touchesShowButtons = false

    /**
     * The buttons pressed and let go ([FIRST_BUTTON], [SECOND_BUTTON]) since the last event, by this
     * one's [buttonState]. An event without the pen in it ([penIn] false: a hand's touch, whose buttons read
     * as none held) changes nothing, or a hand landing while a button is held would let it go. While
     * the pen is [touching], a button that goes missing isn't let go yet: some pens' touch events
     * leave out a button their hover shows held, which would hand the eraser back as the stroke
     * begins. As the pen [lifting] lifts it is let go, unless its touches have never shown a button:
     * then the lift leaves it out too, and the next hover says whether it is still held (let go
     * there and pressed again as the pen hovers on, one press would switch to the eraser and
     * straight back, and the size slider with it). Nor is it let go as the pen [leaving] leaves
     * hover, as it does on its way down onto the glass: some pens' hover exit leaves out a button
     * still held (the Galaxy Tab S6 Lite's), which handed the eraser back just before the stroke,
     * so a press only switched to the eraser and back. Leaving for good, its next hover or touch
     * says.
     */
    fun next(buttonState: Int, penIn: Boolean, touching: Boolean = false, lifting: Boolean = false, leaving: Boolean = false): Pair<Int, Int> {
        if (!penIn) return 0 to 0
        val shown = penButtonsIn(buttonState)
        if ((touching || lifting) && shown != 0) touchesShowButtons = true
        val kept = touching || leaving || (lifting && !touchesShowButtons)
        return change(shown or (if (kept) held else 0), keyHeld)
    }

    /**
     * The pen's [button] ([FIRST_BUTTON] or [SECOND_BUTTON]) came as a key, going [down] or up: the
     * buttons pressed and let go, as for [next]. A system that gives a button both ways, as a key
     * and in the motion events, has it count once: held by either it is held, so a press the
     * other has already given is no new one, and it is let go once neither holds it. Held by a key,
     * motion events that leave it out let nothing go. A key's press while its key already holds it
     * is a press again: its let-go went elsewhere (keys don't repeat here).
     */
    fun key(button: Int, down: Boolean): Pair<Int, Int> {
        if (down) keyHeld = keyHeld and button.inv()
        return change(held, if (down) keyHeld or button else keyHeld and button.inv())
    }

    /** The buttons held now [motion] by the motion events and [keys] by the keys: those pressed and let go since. */
    private fun change(motion: Int, keys: Int): Pair<Int, Int> {
        val before = held or keyHeld
        held = motion
        keyHeld = keys
        val after = held or keyHeld
        return (after and before.inv()) to (before and after.inv())
    }
}

/** Whether a motion event of [action] is the pen on the glass ([PenButtons.next]'s touching), or lifting from it (its lifting). */
internal fun penTouching(action: Int): Boolean = when (action) {
    MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE, MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_POINTER_UP -> true
    else -> false
}

internal fun penLifting(action: Int): Boolean = action == MotionEvent.ACTION_UP

/** Whether a motion event of [action] is the pen leaving hover ([PenButtons.next]'s leaving). */
internal fun penLeaving(action: Int): Boolean = action == MotionEvent.ACTION_HOVER_EXIT

/** Tells a pen's next double-tap from the second press of the one just heard. */
internal class PenDoubleTaps {
    private var heardAt: Long? = null

    /** Whether a press at [at] (ms) is a double-tap of its own. */
    fun isNew(at: Long): Boolean {
        val last = heardAt
        if (last != null && at - last < DOUBLE_TAP_GIVEN_TWICE_MS) return false
        heardAt = at
        return true
    }
}

/** A device named as a pen, as a word of its own ("Smart Pen", not "Open Keyboard"). */
private val PEN_NAME = Regex("""\b(pen|stylus)\b""", RegexOption.IGNORE_CASE)

/**
 * Which of a pen's two side buttons [keyCode] is (true: the second), from a device that has
 * [sources], is of [keyboardType] and is called [name]; null if it is no pen's. Android's own keys
 * for them ([STYLUS_PRIMARY_KEY], [STYLUS_SECONDARY_KEY]) are, from whatever device, where a
 * tablet's system hands them on. Some pens, as Redmi's Smart Pen, give their buttons as Page Up and
 * Page Down. A key's own source says keyboard whatever else its device is, so this goes by the
 * device: a stylus, one without letters, or one named as a pen (a pen paired over Bluetooth may
 * list a whole keyboard's keys). Those keys stay a typing keyboard's own.
 */
internal fun penKeyButton(keyCode: Int, sources: Int, keyboardType: Int, name: String): Boolean? {
    val second = when (keyCode) {
        STYLUS_PRIMARY_KEY -> return false
        STYLUS_SECONDARY_KEY -> return true
        KeyEvent.KEYCODE_PAGE_UP -> false
        KeyEvent.KEYCODE_PAGE_DOWN -> true
        else -> return null
    }
    val stylus = sources and InputDevice.SOURCE_STYLUS == InputDevice.SOURCE_STYLUS
    val pen = stylus || keyboardType != InputDevice.KEYBOARD_TYPE_ALPHABETIC || PEN_NAME.containsMatchIn(name)
    return second.takeIf { pen }
}

/**
 * Whether a key from a device with [sources] called [name] may be a pen's: a stylus, or one named
 * as a pen. What a pen's button sends that the canvas doesn't take goes in the log, once a key.
 */
internal fun maybePenKeys(sources: Int, name: String): Boolean =
    sources and InputDevice.SOURCE_STYLUS == InputDevice.SOURCE_STYLUS || PEN_NAME.containsMatchIn(name)

/**
 * Whether a key goes in the log, for what a pen's button sends that the canvas doesn't take: from a
 * device with [sources] called [name] that may be a pen's ([maybePenKeys]), or, with the pen near
 * ([penNear]), from one that is no typing keyboard: one the system made ([virtual]: a tablet's own
 * pen settings may send their button so) or one without letters (as a touchscreen's).
 */
internal fun keyToTell(sources: Int, name: String, keyboardType: Int, virtual: Boolean, penNear: Boolean): Boolean =
    maybePenKeys(sources, name) || penNear && (virtual || keyboardType != InputDevice.KEYBOARD_TYPE_ALPHABETIC)

/**
 * What the log says of a key a pen's button may have sent, as it went down: [keyName], its
 * [scanCode] and [meta] state, from [device] (as for a pointer: its vendor and product, and a
 * built-in one's name) whose [sources] those are, and whether the pen was near ([penNear]) or the
 * device may be a pen's.
 */
internal fun keyFacts(keyName: String, scanCode: Int, meta: Int, device: String, sources: Int, penNear: Boolean): String =
    "a key %s: %s (scan %d), meta 0x%x, from %s (sources 0x%x)".format(
        java.util.Locale.ROOT, if (penNear) "with the pen near" else "from a pen", keyName, scanCode, meta, device, sources,
    )

/**
 * Whether the system hands a pen's buttons on to apps: Android 14's stylus settings can ignore them
 * all (Ignore all stylus button presses), and then no app hears them, as keys or in the pen's
 * motion events. Null before Android 14, or where the system doesn't say.
 */
internal fun systemHearsStylusButtons(context: Context): Boolean? {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) return null
    return runCatching { Settings.Secure.getInt(context.contentResolver, "stylus_buttons_enabled", 1) != 0 }.getOrNull()
}

/** An input [device] as the log tells it: its vendor and product, and a built-in one's name (one paired over Bluetooth may carry a name its owner gave it). */
internal fun deviceFacts(device: InputDevice?): String {
    device ?: return "no device"
    val builtIn = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && !device.isExternal
    val named = if (builtIn) " \"${device.name}\"" else ""
    return "device %04x:%04x%s".format(java.util.Locale.ROOT, device.vendorId, device.productId, named)
}

/** Each key from each device told once in the log. */
internal class KeysTold {
    private val told = HashSet<Pair<Int, Int>>()

    /** Whether [keyCode] from device [deviceId] is yet to be told (it counts as told now). */
    fun isNew(deviceId: Int, keyCode: Int): Boolean = told.add(deviceId to keyCode)
}

/** Each kind of pointer the canvas has seen from each device, told once in the log. */
internal class PointersTold {
    private val told = HashSet<Triple<Int, Int, Int>>()

    /** Whether a pointer of [toolType] in an event from [source] of device [deviceId] is yet to be told (it counts as told now). */
    fun isNew(deviceId: Int, toolType: Int, source: Int): Boolean = told.add(Triple(deviceId, toolType, source))
}

/** Android's tool types by number. */
private val TOOL_NAMES = listOf("unknown", "finger", "stylus", "mouse", "eraser", "palm")

/**
 * What the log says of a kind of pointer the first time it comes ([what]: down, or hovering): its
 * [device] (its vendor and product, and a built-in one's name), [toolType] and event [source],
 * what the canvas takes it for ([kind]), its first [pressure] and the pressure its device says it
 * gives ([pressureAxis], least to most; null, none), the [buttons] held and how big its touch is
 * ([touchMajor] pixels): what a report of a pen that doesn't paint needs.
 */
internal fun pointerFacts(
    what: String,
    device: String,
    toolType: Int,
    source: Int,
    kind: PointerKind,
    pressure: Float,
    pressureAxis: ClosedFloatingPointRange<Float>?,
    buttons: Int,
    touchMajor: Float,
): String {
    val tool = TOOL_NAMES.getOrNull(toolType) ?: "$toolType"
    val axis = pressureAxis?.let { "%.2f to %.2f".format(java.util.Locale.ROOT, it.start, it.endInclusive) } ?: "none"
    return "a pointer %s: %s, tool %s, source 0x%x, taken for %s; pressure %.3f (its device gives %s); buttons 0x%x; touch %.1f px".format(
        java.util.Locale.ROOT, what, device, tool, source, kind.name.lowercase(java.util.Locale.ROOT), pressure, axis, buttons, touchMajor,
    )
}

/**
 * What the log says of a pen's buttons the first time the pen comes: the keys its device says its
 * buttons may come as ([keys], their names: Android's own keys for a pen's buttons there say it
 * has those buttons), its device's [sources], and whether the system hands them on to apps
 * ([systemHears]: see [systemHearsStylusButtons]).
 */
internal fun penButtonKeysFacts(keys: List<String>, sources: Int, systemHears: Boolean?): String {
    val system = when (systemHears) {
        true -> "the system hands stylus buttons on"
        false -> "the system ignores stylus buttons (Ignore all stylus button presses is on)"
        null -> "the system says nothing of stylus buttons"
    }
    return "its buttons as keys: %s; its device's sources 0x%x; %s".format(java.util.Locale.ROOT, keys.joinToString().ifEmpty { "none said" }, sources, system)
}

/** Each pen device's buttons, as its events show them, told once in the log. */
internal class PenButtonsTold {
    private val told = HashSet<Triple<Int, Int, Int>>()

    /**
     * Whether [buttons] held, with [actionButton] (the button a press or let-go of its own names;
     * 0 for other events), from device [deviceId] are yet to be told (they count as told now). None
     * held and none named never are.
     */
    fun isNew(deviceId: Int, buttons: Int, actionButton: Int): Boolean =
        (buttons != 0 || actionButton != 0) && told.add(Triple(deviceId, buttons, actionButton))
}

/**
 * What the log says of a pen's buttons the first time its device's events show them so: the
 * [buttons] held in an event of [action] (its name), the button a press or let-go of its own names
 * ([actionButton]), the pointer's [toolType] and the event's [source]: how a pen's buttons come.
 */
internal fun penButtonsFacts(action: String, buttons: Int, actionButton: Int, toolType: Int, source: Int, deviceId: Int): String {
    val tool = TOOL_NAMES.getOrNull(toolType) ?: "$toolType"
    return "a pen's buttons: 0x%x in %s (its button 0x%x), tool %s, source 0x%x, from device %d".format(
        java.util.Locale.ROOT, buttons, action, actionButton, tool, source, deviceId,
    )
}

/** Each device's first pen stroke, its pressures summed up for the log: whether the pen gives a pressure, and how much. */
internal class PenStrokesTold {
    private val told = HashSet<Int>()

    /** The device whose first stroke this is (none: not being summed up), its samples and its least and most pressure. */
    private var device: Int? = null
    private var count = 0
    private var least = 0f
    private var most = 0f

    /** A pen's stroke began on device [deviceId]: summed up if it is that device's first. */
    fun began(deviceId: Int) {
        device = deviceId.takeIf { it !in told }
        count = 0
        least = Float.POSITIVE_INFINITY
        most = Float.NEGATIVE_INFINITY
    }

    /** Whether the stroke's samples are being summed up. */
    val summing get() = device != null

    /** One of its samples' [pressure]. */
    fun sample(pressure: Float) {
        if (device == null) return
        count++
        least = minOf(least, pressure)
        most = maxOf(most, pressure)
    }

    /** The stroke lifted (or was called off): the line for the log, if it was its device's first. */
    fun lifted(): String? {
        val d = device ?: return null
        device = null
        told += d
        if (count == 0) return "the first pen stroke from device $d: no samples"
        return "the first pen stroke from device %d: %d samples, pressure %.3f to %.3f".format(java.util.Locale.ROOT, d, count, least, most)
    }
}
