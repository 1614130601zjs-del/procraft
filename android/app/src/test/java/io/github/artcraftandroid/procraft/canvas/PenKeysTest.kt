package io.github.artcraftandroid.procraft.canvas

import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import io.github.artcraftandroid.procraft.core.GestureAction
import io.github.artcraftandroid.procraft.core.PointerKind
import io.github.artcraftandroid.procraft.core.QuickAction
import io.github.artcraftandroid.procraft.core.TouchSettings
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PenKeysTest {
    private val up = KeyEvent.KEYCODE_PAGE_UP
    private val down = KeyEvent.KEYCODE_PAGE_DOWN
    private val keyboard = InputDevice.SOURCE_KEYBOARD
    private val letters = InputDevice.KEYBOARD_TYPE_ALPHABETIC
    private val noLetters = InputDevice.KEYBOARD_TYPE_NON_ALPHABETIC

    @Test
    fun aDoubleTapGivenTwiceCountsOnce() {
        val taps = PenDoubleTaps()
        assertEquals(true, taps.isNew(1_000))
        assertEquals(false, taps.isNew(1_020))
        // the next one, soon after, measured from the first of the pair
        assertEquals(true, taps.isNew(1_320))
        assertEquals(false, taps.isNew(1_340))
    }

    @Test
    fun aPensPageKeysAreItsFirstAndSecondButton() {
        val pen = keyboard or InputDevice.SOURCE_STYLUS
        assertEquals(false, penKeyButton(up, pen, noLetters, "touch"))
        assertEquals(true, penKeyButton(down, pen, noLetters, "touch"))
    }

    @Test
    fun aDeviceThatIsAStylusToo() {
        val touchScreen = keyboard or InputDevice.SOURCE_TOUCHSCREEN or InputDevice.SOURCE_STYLUS
        assertEquals(false, penKeyButton(up, touchScreen, letters, "digitizer"))
        val bluetooth = keyboard or InputDevice.SOURCE_BLUETOOTH_STYLUS
        assertEquals(true, penKeyButton(down, bluetooth, letters, "digitizer"))
    }

    @Test
    fun aKeyOnlyDeviceWithoutLetters() {
        assertEquals(false, penKeyButton(up, keyboard, noLetters, "hid-keys"))
    }

    @Test
    fun aDeviceNamedAsAPenThoughItListsAWholeKeyboard() {
        for (name in listOf("Redmi Smart Pen", "Xiaomi Smart Pen Keyboard", "pen", "S-PEN", "Active Stylus")) {
            assertEquals(name, true, penKeyButton(down, keyboard, letters, name))
        }
    }

    @Test
    fun aTypingKeyboardKeepsItsPageKeys() {
        for (name in listOf("Logitech K380", "AT Translated Set 2 keyboard", "Virtual", "Open Keyboard", "Pendragon 60", "Spen")) {
            assertNull(name, penKeyButton(up, keyboard, letters, name))
            assertNull(name, penKeyButton(down, keyboard, letters, name))
        }
    }

    @Test
    fun noOtherKeyIsAButton() {
        val pen = keyboard or InputDevice.SOURCE_STYLUS
        for (key in listOf(KeyEvent.KEYCODE_VOLUME_UP, KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_MOVE_HOME, KeyEvent.KEYCODE_STYLUS_BUTTON_TAIL)) {
            assertNull(penKeyButton(key, pen, noLetters, "Smart Pen"))
        }
    }

    /**
     * Android's own keys for a pen's first and second buttons are those buttons from whatever
     * device gives them, where a tablet's own system hands them on (#440): a pen's own, the
     * touchscreen it is read through, or one the system makes.
     */
    @Test
    fun android_s_own_keys_for_a_pen_s_buttons_are_its_first_and_second_from_any_device() {
        assertEquals(KeyEvent.KEYCODE_STYLUS_BUTTON_PRIMARY, STYLUS_PRIMARY_KEY)
        assertEquals(KeyEvent.KEYCODE_STYLUS_BUTTON_SECONDARY, STYLUS_SECONDARY_KEY)
        val devices = listOf(
            Triple(keyboard or InputDevice.SOURCE_STYLUS or InputDevice.SOURCE_TOUCHSCREEN, noLetters, "lenovo-stylus"),
            Triple(keyboard or InputDevice.SOURCE_TOUCHSCREEN, noLetters, "NVTCapacitiveTouchScreen"),
            Triple(keyboard, letters, "Virtual"),
        )
        for ((sources, type, name) in devices) {
            assertEquals(name, false, penKeyButton(KeyEvent.KEYCODE_STYLUS_BUTTON_PRIMARY, sources, type, name))
            assertEquals(name, true, penKeyButton(KeyEvent.KEYCODE_STYLUS_BUTTON_SECONDARY, sources, type, name))
            // its third button and its tail are the system's (a tail opens notes)
            assertNull(name, penKeyButton(KeyEvent.KEYCODE_STYLUS_BUTTON_TERTIARY, sources, type, name))
            assertNull(name, penKeyButton(KeyEvent.KEYCODE_STYLUS_BUTTON_TAIL, sources, type, name))
        }
    }

    /**
     * A button a system gives both as a key and in the pen's motion events, in either order, is one
     * press and one let-go (#440).
     */
    @Test
    fun a_button_given_as_a_key_and_in_motion_events_too_counts_once() {
        val first = MotionEvent.BUTTON_STYLUS_PRIMARY
        val buttons = PenButtons()
        // the key first, then the hover events with it: one press
        assertEquals(FIRST_BUTTON to 0, buttons.key(FIRST_BUTTON, down = true))
        assertEquals(0 to 0, buttons.next(first, penIn = true))
        // its key let go first, then the hover events without it: one let-go, as they show it gone
        assertEquals(0 to 0, buttons.key(FIRST_BUTTON, down = false))
        assertEquals(0 to FIRST_BUTTON, buttons.next(0, penIn = true))
        // the hover events first, then the key: one press; and one let-go as the last lets go
        assertEquals(FIRST_BUTTON to 0, buttons.next(first, penIn = true))
        assertEquals(0 to 0, buttons.key(FIRST_BUTTON, down = true))
        assertEquals(0 to 0, buttons.next(0, penIn = true))
        assertEquals(0 to FIRST_BUTTON, buttons.key(FIRST_BUTTON, down = false))
    }

    /** A button that comes only as a key is held until its key lets go, whatever the pen's events leave out (#440). */
    @Test
    fun a_button_that_comes_only_as_a_key_is_held_until_its_key_lets_go() {
        val buttons = PenButtons()
        assertEquals(SECOND_BUTTON to 0, buttons.key(SECOND_BUTTON, down = true))
        // hover and touch events that never show it let nothing go: held to erase, it erases on
        assertEquals(0 to 0, buttons.next(0, penIn = true))
        assertEquals(0 to 0, buttons.next(0, penIn = true, touching = true))
        assertEquals(0 to 0, buttons.next(0, penIn = true, lifting = true))
        assertEquals(0 to 0, buttons.next(0, penIn = true, leaving = true))
        assertEquals(0 to SECOND_BUTTON, buttons.key(SECOND_BUTTON, down = false))
        // the other, held by its events meanwhile, is its own
        assertEquals(SECOND_BUTTON to 0, buttons.key(SECOND_BUTTON, down = true))
        assertEquals(FIRST_BUTTON to 0, buttons.next(MotionEvent.BUTTON_STYLUS_PRIMARY, penIn = true))
        assertEquals(0 to SECOND_BUTTON, buttons.key(SECOND_BUTTON, down = false))
        assertEquals(0 to FIRST_BUTTON, buttons.next(0, penIn = true))
        // a let-go that went elsewhere (the canvas away): the next press of its key is a press again
        assertEquals(FIRST_BUTTON to 0, buttons.key(FIRST_BUTTON, down = true))
        assertEquals(FIRST_BUTTON to 0, buttons.key(FIRST_BUTTON, down = true))
        assertEquals(0 to FIRST_BUTTON, buttons.key(FIRST_BUTTON, down = false))
        // and a let-go with none held lets nothing go
        assertEquals(0 to 0, buttons.key(FIRST_BUTTON, down = false))
    }

    @Test
    fun aPensButtonsArePressedAndLetGoByWhatItsEventsSay() {
        val first = MotionEvent.BUTTON_STYLUS_PRIMARY
        val second = MotionEvent.BUTTON_STYLUS_SECONDARY
        val buttons = PenButtons()
        assertEquals(FIRST_BUTTON to 0, buttons.next(first, penIn = true))
        // still held: nothing new; another button's state that isn't a pen's counts for nothing
        assertEquals(0 to 0, buttons.next(first or MotionEvent.BUTTON_PRIMARY, penIn = true))
        // a hand landing while it is held reads as none held, and lets nothing go
        assertEquals(0 to 0, buttons.next(0, penIn = false))
        assertEquals(SECOND_BUTTON to FIRST_BUTTON, buttons.next(second, penIn = true))
        assertEquals(0 to SECOND_BUTTON, buttons.next(0, penIn = true))
    }

    @Test
    fun a_pen_s_second_button_is_heard_whichever_way_its_driver_gives_it() {
        val buttons = PenButtons()
        // as older drivers give a pen's buttons: the mouse's right and middle buttons
        assertEquals(SECOND_BUTTON to 0, buttons.next(MotionEvent.BUTTON_TERTIARY, penIn = true))
        assertEquals(0 to SECOND_BUTTON, buttons.next(0, penIn = true))
        assertEquals(FIRST_BUTTON to 0, buttons.next(MotionEvent.BUTTON_SECONDARY, penIn = true))
        assertEquals(0 to FIRST_BUTTON, buttons.next(0, penIn = true))
        // one button given both ways at once is still one press
        val both = MotionEvent.BUTTON_STYLUS_SECONDARY or MotionEvent.BUTTON_TERTIARY
        assertEquals(SECOND_BUTTON to 0, buttons.next(both, penIn = true))
        assertEquals(0 to 0, buttons.next(MotionEvent.BUTTON_TERTIARY, penIn = true))
        assertEquals(0 to SECOND_BUTTON, buttons.next(0, penIn = true))
        // the two pressed in one event are both pressed
        val two = MotionEvent.BUTTON_STYLUS_PRIMARY or MotionEvent.BUTTON_STYLUS_SECONDARY
        assertEquals((FIRST_BUTTON or SECOND_BUTTON) to 0, buttons.next(two, penIn = true))
        assertEquals(0 to (FIRST_BUTTON or SECOND_BUTTON), buttons.next(0, penIn = true))
        // a mouse's right or middle button (no pen in the event) is no pen's
        assertEquals(0 to 0, buttons.next(MotionEvent.BUTTON_SECONDARY or MotionEvent.BUTTON_TERTIARY, penIn = false))
        assertEquals(0, penButtonsIn(MotionEvent.BUTTON_PRIMARY or MotionEvent.BUTTON_BACK or MotionEvent.BUTTON_FORWARD))
    }

    @Test
    fun a_pen_s_second_button_that_comes_as_a_key_is_its_second() {
        // as Redmi's Smart Pen gives its two buttons: Page Up, Page Down
        val pen = keyboard or InputDevice.SOURCE_STYLUS
        assertEquals(true, penKeyButton(down, pen, noLetters, "Redmi Smart Pen"))
        assertEquals(true, penKeyButton(down, keyboard, letters, "Redmi Smart Pen"))
        assertEquals(false, penKeyButton(up, keyboard, letters, "Redmi Smart Pen"))
    }

    @Test
    fun a_button_held_over_the_canvas_isn_t_let_go_by_touch_events_that_leave_it_out() {
        val first = MotionEvent.BUTTON_STYLUS_PRIMARY
        val buttons = PenButtons()
        // held while hovering
        assertEquals(FIRST_BUTTON to 0, buttons.next(first, penIn = true))
        // the pen touches and moves, its events without the button: still held
        assertEquals(0 to 0, buttons.next(0, penIn = true, touching = true))
        assertEquals(0 to 0, buttons.next(0, penIn = true, touching = true))
        // lifted (or hovering) without it: let go
        assertEquals(0 to FIRST_BUTTON, buttons.next(0, penIn = true))
        // pressed while touching still counts at once
        assertEquals(FIRST_BUTTON to 0, buttons.next(first, penIn = true, touching = true))
        assertEquals(0 to FIRST_BUTTON, buttons.next(0, penIn = true))
    }

    @Test
    fun a_button_held_through_a_stroke_whose_events_leave_it_out_is_one_press() {
        val first = MotionEvent.BUTTON_STYLUS_PRIMARY
        val buttons = PenButtons()
        // pressed hovering: once
        assertEquals(FIRST_BUTTON to 0, buttons.next(first, penIn = true))
        // the stroke, its lift too, without it: still held, not let go and pressed again as the pen
        // hovers on with it (which switched to the eraser and straight back)
        assertEquals(0 to 0, buttons.next(0, penIn = true, touching = true))
        assertEquals(0 to 0, buttons.next(0, penIn = true, lifting = true))
        assertEquals(0 to 0, buttons.next(first, penIn = true))
        // let go hovering
        assertEquals(0 to FIRST_BUTTON, buttons.next(0, penIn = true))
        // the same, let go during the stroke: the next hover says so
        assertEquals(FIRST_BUTTON to 0, buttons.next(first, penIn = true))
        assertEquals(0 to 0, buttons.next(0, penIn = true, touching = true))
        assertEquals(0 to 0, buttons.next(0, penIn = true, lifting = true))
        assertEquals(0 to FIRST_BUTTON, buttons.next(0, penIn = true))
    }

    /** The buttons pressed and let go by an event of [action] with [buttonState], as the canvas reads one. */
    private fun PenButtons.event(action: Int, buttonState: Int) =
        next(buttonState, penIn = true, penTouching(action), penLifting(action), penLeaving(action))

    @Test
    fun a_button_held_as_the_pen_goes_down_is_still_held_though_its_hover_exit_leaves_it_out() {
        // #322: the Galaxy Tab S6 Lite's S Pen, Erase's Pen button on: held while hovering, then
        // drawing. Its hover exit and touches leave the button out: it is held all through, one
        // press, let go only when a hover says so
        val first = MotionEvent.BUTTON_STYLUS_PRIMARY
        val b = PenButtons()
        assertEquals(0 to 0, b.event(MotionEvent.ACTION_HOVER_MOVE, 0))
        assertEquals(FIRST_BUTTON to 0, b.event(MotionEvent.ACTION_HOVER_MOVE, first))
        assertEquals(0 to 0, b.event(MotionEvent.ACTION_HOVER_EXIT, 0))
        assertEquals(0 to 0, b.event(MotionEvent.ACTION_DOWN, 0))
        assertEquals(0 to 0, b.event(MotionEvent.ACTION_MOVE, 0))
        assertEquals(0 to 0, b.event(MotionEvent.ACTION_UP, 0))
        assertEquals(0 to 0, b.event(MotionEvent.ACTION_HOVER_ENTER, first))
        assertEquals(0 to FIRST_BUTTON, b.event(MotionEvent.ACTION_HOVER_MOVE, 0))
        // a click while hovering is still a press and a let go
        assertEquals(FIRST_BUTTON to 0, b.event(MotionEvent.ACTION_HOVER_MOVE, first))
        assertEquals(0 to FIRST_BUTTON, b.event(MotionEvent.ACTION_HOVER_MOVE, 0))
        // let go out of range: the pen's next hover lets it go
        assertEquals(FIRST_BUTTON to 0, b.event(MotionEvent.ACTION_HOVER_MOVE, first))
        assertEquals(0 to 0, b.event(MotionEvent.ACTION_HOVER_EXIT, 0))
        assertEquals(0 to FIRST_BUTTON, b.event(MotionEvent.ACTION_HOVER_ENTER, 0))
        // a pen whose touches show the button: one press and one let go, never let go and pressed
        // again on the way down (which, left alone in Gesture controls, switched to the eraser and
        // straight back)
        val shows = PenButtons()
        assertEquals(FIRST_BUTTON to 0, shows.event(MotionEvent.ACTION_HOVER_MOVE, first))
        assertEquals(0 to 0, shows.event(MotionEvent.ACTION_HOVER_EXIT, 0))
        assertEquals(0 to 0, shows.event(MotionEvent.ACTION_DOWN, first))
        assertEquals(0 to 0, shows.event(MotionEvent.ACTION_MOVE, first))
        assertEquals(0 to FIRST_BUTTON, shows.event(MotionEvent.ACTION_UP, 0))
        assertEquals(true, penLeaving(MotionEvent.ACTION_HOVER_EXIT))
        for (a in listOf(MotionEvent.ACTION_HOVER_MOVE, MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)) {
            assertEquals(false, penLeaving(a))
        }
    }

    @Test
    fun a_pen_whose_touches_show_its_buttons_lets_go_as_it_lifts_without_one() {
        val first = MotionEvent.BUTTON_STYLUS_PRIMARY
        val buttons = PenButtons()
        // pressed and let go during strokes, a pen with no hover at all: each lift says
        assertEquals(FIRST_BUTTON to 0, buttons.next(first, penIn = true, touching = true))
        assertEquals(0 to FIRST_BUTTON, buttons.next(0, penIn = true, lifting = true))
        // held into the next stroke, let go before it lifts
        assertEquals(FIRST_BUTTON to 0, buttons.next(first, penIn = true, touching = true))
        assertEquals(0 to 0, buttons.next(0, penIn = true, touching = true))
        assertEquals(0 to FIRST_BUTTON, buttons.next(0, penIn = true, lifting = true))
    }

    @Test
    fun which_events_are_the_pen_on_the_glass_and_lifting() {
        for (a in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE, MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_POINTER_UP)) {
            assertEquals(true, penTouching(a))
            assertEquals(false, penLifting(a))
        }
        assertEquals(true, penLifting(MotionEvent.ACTION_UP))
        assertEquals(false, penTouching(MotionEvent.ACTION_UP))
        for (a in listOf(MotionEvent.ACTION_HOVER_MOVE, MotionEvent.ACTION_HOVER_EXIT, MotionEvent.ACTION_BUTTON_PRESS, MotionEvent.ACTION_BUTTON_RELEASE, MotionEvent.ACTION_CANCEL)) {
            assertEquals(false, penTouching(a))
            assertEquals(false, penLifting(a))
        }
    }

    @Test
    fun a_mouse_and_a_touchpads_pointer_are_the_mouse_and_a_touchpads_swipes_fingers() {
        val screen = InputDevice.SOURCE_TOUCHSCREEN
        val mouse = InputDevice.SOURCE_MOUSE
        assertEquals(PointerKind.STYLUS, pointerKind(MotionEvent.TOOL_TYPE_STYLUS, screen or InputDevice.SOURCE_STYLUS))
        assertEquals(PointerKind.STYLUS_ERASER, pointerKind(MotionEvent.TOOL_TYPE_ERASER, InputDevice.SOURCE_STYLUS))
        assertEquals(PointerKind.FINGER, pointerKind(MotionEvent.TOOL_TYPE_FINGER, screen))
        assertEquals(PointerKind.MOUSE, pointerKind(MotionEvent.TOOL_TYPE_MOUSE, mouse))
        // a touchpad moving the pointer comes as a finger from the mouse's source
        assertEquals(PointerKind.MOUSE, pointerKind(MotionEvent.TOOL_TYPE_FINGER, mouse or InputDevice.SOURCE_TOUCHPAD))
        assertEquals(PointerKind.MOUSE, pointerKind(MotionEvent.TOOL_TYPE_UNKNOWN, mouse))
        // its two-finger swipe, its three-finger swipe and its pinch move the view as fingers do
        for (gesture in listOf(3, 4, 5)) assertEquals(PointerKind.FINGER, pointerKind(MotionEvent.TOOL_TYPE_FINGER, mouse, gesture))
        // a pen's own source says nothing of a mouse
        assertEquals(PointerKind.STYLUS, pointerKind(MotionEvent.TOOL_TYPE_STYLUS, mouse))
    }

    @Test
    fun only_a_mouses_primary_button_paints() {
        assertEquals(true, mousePressPaints(MotionEvent.BUTTON_PRIMARY))
        assertEquals(true, mousePressPaints(MotionEvent.BUTTON_PRIMARY or MotionEvent.BUTTON_SECONDARY))
        // a touchpad's tap, or a press made up by the system, says of no button
        assertEquals(true, mousePressPaints(0))
        for (other in listOf(MotionEvent.BUTTON_SECONDARY, MotionEvent.BUTTON_TERTIARY, MotionEvent.BUTTON_BACK, MotionEvent.BUTTON_FORWARD)) {
            assertEquals(false, mousePressPaints(other))
        }
    }

    /** The touch settings as the shared touches ship them: a mouse paints as the pen does. */
    private fun shipped(fingerPaint: Boolean, oneFingerPan: Boolean, modelFingerPaint: Boolean) = TouchSettings(
        fingerPaint = fingerPaint, oneFingerPan = oneFingerPan, undoTaps = true, rotate = true, modelFingerPaint = modelFingerPaint,
        drawAndHold = true, touch = null, pen = null, hold = GestureAction.EYEDROPPER, modifyTouch = null, modifyPen = null,
        fourTap = null, threeSwipe = null, penButton = null, penSecondButton = null, scrub = true, hoverTouch = false,
        holdMs = 400.0, quickshapeMs = 650.0, rapidUndoMs = 650.0, liquifyRoll = true,
    )

    @Test
    fun on_the_tablet_with_painting_with_a_finger_off_the_mouse_paints_nothing_as_a_finger() {
        assertEquals(false, shipped(fingerPaint = false, oneFingerPan = true, modelFingerPaint = false).pointerFollowsTouch)
        for ((paint, pan) in listOf(false to true, false to false, true to false)) {
            val tablet = tabletTouchSettings(shipped(paint, pan, modelFingerPaint = false))
            // the mouse does what a finger is set to: the finger's settings kept as they were
            assertEquals(true, tablet.pointerFollowsTouch)
            assertEquals(shipped(paint, pan, modelFingerPaint = false), tablet.copy(pointerFollowsTouch = false))
        }
    }

    @Test
    fun the_pen_buttons_set_in_pen_buttons_go_to_the_touches_and_nothing_else_changes() {
        val gestures = shipped(fingerPaint = true, oneFingerPan = false, modelFingerPaint = false)
        // as they start: what Gesture controls say
        val plain = tabletTouchSettings(gestures, listOf(null, null))
        assertNull(plain.penButtonDoes)
        assertNull(plain.penSecondButtonDoes)
        assertEquals(plain, tabletTouchSettings(gestures))
        // one button left to swap the eraser, the other set to undo
        val undo = tabletTouchSettings(gestures, listOf(null, QuickAction.UNDO))
        assertNull(undo.penButtonDoes)
        assertEquals(QuickAction.UNDO, undo.penSecondButtonDoes)
        assertEquals(plain, undo.copy(penSecondButtonDoes = null))
        val both = tabletTouchSettings(gestures, listOf(QuickAction.REDO, QuickAction.UNDO))
        assertEquals(QuickAction.REDO to QuickAction.UNDO, both.penButtonDoes to both.penSecondButtonDoes)
        // a plugin's action on the second, the rest as it was
        assertNull(both.penButtonRuns)
        val palette = tabletTouchSettings(gestures, listOf(QuickAction.REDO, null), listOf(null, "org.example.palette.open"))
        assertEquals("org.example.palette.open", palette.penSecondButtonRuns)
        assertEquals(tabletTouchSettings(gestures, listOf(QuickAction.REDO, null)), palette.copy(penSecondButtonRuns = null))
    }

    @Test
    fun a_key_a_pen_sends_that_isnt_taken_is_told_once() {
        assertEquals(true, maybePenKeys(keyboard or InputDevice.SOURCE_STYLUS, "Touch"))
        assertEquals(true, maybePenKeys(keyboard, "Xiaomi Smart Pen"))
        assertEquals(false, maybePenKeys(keyboard, "Virtual"))
        assertEquals(false, maybePenKeys(keyboard, "Open Keyboard"))
        val told = KeysTold()
        assertEquals(true, told.isNew(7, KeyEvent.KEYCODE_F21))
        assertEquals(false, told.isNew(7, KeyEvent.KEYCODE_F21))
        assertEquals(true, told.isNew(7, KeyEvent.KEYCODE_Z))
        assertEquals(true, told.isNew(8, KeyEvent.KEYCODE_F21))
    }

    /**
     * A key a pen's button may send goes in the log (#440): from a device that may be a pen's,
     * whenever; with the pen near, from a touchscreen's keys or one the system made, but never from
     * a typing keyboard, nor any with the pen away.
     */
    @Test
    fun a_key_that_comes_with_the_pen_near_is_told_unless_a_keyboard_typed_it() {
        val screen = keyboard or InputDevice.SOURCE_TOUCHSCREEN
        assertEquals(true, keyToTell(keyboard or InputDevice.SOURCE_STYLUS, "lenovo-stylus", noLetters, virtual = false, penNear = false))
        assertEquals(true, keyToTell(keyboard, "Lenovo Tab Pen Plus", letters, virtual = false, penNear = false))
        assertEquals(true, keyToTell(screen, "NVTCapacitiveTouchScreen", noLetters, virtual = false, penNear = true))
        assertEquals(true, keyToTell(keyboard, "Virtual", letters, virtual = true, penNear = true))
        assertEquals(false, keyToTell(screen, "NVTCapacitiveTouchScreen", noLetters, virtual = false, penNear = false))
        assertEquals(false, keyToTell(keyboard, "Virtual", letters, virtual = true, penNear = false))
        assertEquals(false, keyToTell(keyboard, "Logitech K380", letters, virtual = false, penNear = true))
        assertEquals(
            "a key with the pen near: KEYCODE_F21 (scan 191), meta 0x0, from device 0000:0000 \"NVTCapacitiveTouchScreen\" (sources 0x1103)",
            keyFacts("KEYCODE_F21", 191, 0, "device 0000:0000 \"NVTCapacitiveTouchScreen\"", screen, penNear = true),
        )
        assertEquals(
            "a key from a pen: KEYCODE_STYLUS_BUTTON_PRIMARY (scan 331), meta 0x0, from device 17ef:6161 (sources 0x4103)",
            keyFacts("KEYCODE_STYLUS_BUTTON_PRIMARY", 331, 0, "device 17ef:6161", keyboard or InputDevice.SOURCE_STYLUS, penNear = false),
        )
    }

    /**
     * What a pen's buttons send goes in the log (#440): the first time the pen comes, the keys its
     * device says its buttons may come as and whether the system hands them on; then each new
     * state of its buttons its events show, once.
     */
    @Test
    fun the_log_tells_how_a_pen_s_buttons_come() {
        assertEquals(
            "its buttons as keys: KEYCODE_STYLUS_BUTTON_PRIMARY, KEYCODE_STYLUS_BUTTON_SECONDARY; its device's sources 0x5103; " +
                "the system hands stylus buttons on",
            penButtonKeysFacts(listOf("KEYCODE_STYLUS_BUTTON_PRIMARY", "KEYCODE_STYLUS_BUTTON_SECONDARY"), 0x5103, true),
        )
        assertEquals(
            "its buttons as keys: none said; its device's sources 0x5002; the system ignores stylus buttons (Ignore all stylus button presses is on)",
            penButtonKeysFacts(emptyList(), 0x5002, false),
        )
        assertEquals(
            "its buttons as keys: none said; its device's sources 0x5002; the system says nothing of stylus buttons",
            penButtonKeysFacts(emptyList(), 0x5002, null),
        )
        val told = PenButtonsTold()
        // none held, none named: nothing to tell
        assertEquals(false, told.isNew(4, 0, 0))
        assertEquals(true, told.isNew(4, MotionEvent.BUTTON_STYLUS_PRIMARY, 0))
        assertEquals(false, told.isNew(4, MotionEvent.BUTTON_STYLUS_PRIMARY, 0))
        // its own press of the button, and the let-go naming it with none held, are told apart
        assertEquals(true, told.isNew(4, MotionEvent.BUTTON_STYLUS_PRIMARY, MotionEvent.BUTTON_STYLUS_PRIMARY))
        assertEquals(true, told.isNew(4, 0, MotionEvent.BUTTON_STYLUS_PRIMARY))
        assertEquals(true, told.isNew(5, MotionEvent.BUTTON_STYLUS_PRIMARY, 0))
        assertEquals(
            "a pen's buttons: 0x20 in ACTION_BUTTON_PRESS (its button 0x20), tool stylus, source 0x5002, from device 4",
            penButtonsFacts("ACTION_BUTTON_PRESS", 0x20, 0x20, MotionEvent.TOOL_TYPE_STYLUS, 0x5002, 4),
        )
        assertEquals(
            "a pen's buttons: 0x1 in ACTION_HOVER_MOVE (its button 0x0), tool eraser, source 0x5002, from device 4",
            penButtonsFacts("ACTION_HOVER_MOVE", 0x1, 0, MotionEvent.TOOL_TYPE_ERASER, 0x5002, 4),
        )
    }

    @Test
    fun on_the_tablet_the_mouse_turns_a_model_as_a_finger_unless_a_finger_paints_it() {
        for (modelPaint in listOf(false, true)) {
            val tablet = tabletTouchSettings(shipped(fingerPaint = true, oneFingerPan = false, modelFingerPaint = modelPaint))
            assertEquals(true, tablet.pointerFollowsTouch)
            assertEquals(modelPaint, tablet.modelFingerPaint)
        }
    }

    @Test
    fun a_pen_whose_driver_gives_no_tool_type_is_still_the_pen() {
        val screen = InputDevice.SOURCE_TOUCHSCREEN
        val unknown = MotionEvent.TOOL_TYPE_UNKNOWN
        // a phone's built-in pen, its tool type left unknown, from the touchscreen and the stylus
        assertEquals(PointerKind.STYLUS, pointerKind(unknown, screen or InputDevice.SOURCE_STYLUS))
        assertEquals(PointerKind.STYLUS, pointerKind(unknown, InputDevice.SOURCE_STYLUS))
        // one paired over Bluetooth, its events marked so, or fused into the touchscreen's
        assertEquals(PointerKind.STYLUS, pointerKind(unknown, InputDevice.SOURCE_BLUETOOTH_STYLUS))
        assertEquals(PointerKind.STYLUS, pointerKind(unknown, screen or InputDevice.SOURCE_BLUETOOTH_STYLUS))
        // and one whose device is a mouse as well: the pen, not the mouse (which paints at no pressure)
        assertEquals(PointerKind.STYLUS, pointerKind(unknown, InputDevice.SOURCE_MOUSE or InputDevice.SOURCE_STYLUS))
        // a pen's tip and eraser end as ever, whatever else the source says
        for (source in listOf(screen, screen or InputDevice.SOURCE_STYLUS, InputDevice.SOURCE_BLUETOOTH_STYLUS, InputDevice.SOURCE_MOUSE)) {
            assertEquals(PointerKind.STYLUS, pointerKind(MotionEvent.TOOL_TYPE_STYLUS, source))
            assertEquals(PointerKind.STYLUS_ERASER, pointerKind(MotionEvent.TOOL_TYPE_ERASER, source))
        }
        // an unknown tool from the touchscreen alone, or a finger in an event the pen is in, stays a finger
        assertEquals(PointerKind.FINGER, pointerKind(unknown, screen))
        assertEquals(PointerKind.FINGER, pointerKind(MotionEvent.TOOL_TYPE_FINGER, screen or InputDevice.SOURCE_STYLUS))
        // (a palm's tool type is no pen's)
        assertEquals(PointerKind.FINGER, pointerKind(5, screen or InputDevice.SOURCE_STYLUS))
    }

    /**
     * A USB pen tablet or pen display that gives its pen as a finger (Huion's, Gaomon's, UGEE's and
     * XP-Pen's in their Android mode) has it taken for the pen, by the device's vendor or name: it
     * paints with the pen's settings and pressure, and is never a palm. Its own touchscreen (a pen
     * display's, named so), the tablet's own screen and other devices' fingers stay fingers.
     */
    @Test
    fun a_pen_tablet_that_gives_its_pen_as_a_finger_paints_as_the_pen() {
        val screen = InputDevice.SOURCE_TOUCHSCREEN
        val finger = MotionEvent.TOOL_TYPE_FINGER
        // by vendor (Huion and Gaomon 0x256c, UGEE and XP-Pen 0x28bd), or by name
        assertEquals(true, penTabletDevice(0x256c, "HUION Huion Tablet_H640P"))
        assertEquals(true, penTabletDevice(0x256c, "GAOMON Gaomon Tablet_M10K"))
        assertEquals(true, penTabletDevice(0x28bd, "UGTABLET 6 inch PenTablet"))
        assertEquals(true, penTabletDevice(0, "HUION Kamvas 13"))
        assertEquals(true, penTabletDevice(0x1234, "XP-Pen Deco 01 V2"))
        assertEquals(true, penTabletDevice(0x1234, "UGEE M708"))
        assertEquals(true, penTabletDevice(0x1234, "HANVON PenTablet"))
        // not a pen display's own touchscreen, a tablet's built-in screen or pen, nor a Wacom (its fingers are fingers)
        assertEquals(false, penTabletDevice(0x28bd, "UGTABLET Artist Pro 16TP Touch"))
        assertEquals(false, penTabletDevice(0x256c, "HUION Kamvas Pro 13 Touchscreen"))
        assertEquals(false, penTabletDevice(0, "NVTCapacitiveTouchScreen"))
        assertEquals(false, penTabletDevice(0, "NVTCapacitivePen"))
        assertEquals(false, penTabletDevice(0x056a, "Wacom Intuos S Finger"))
        assertEquals(false, penTabletDevice(0, "sec_e-pen"))
        // nor a pen tablet maker's own Android tablet's built-in screen, whatever it is named
        assertEquals(false, penTabletDevice(0x28bd, "UGEE touch panel", builtIn = true))
        assertEquals(false, penTabletDevice(0x28bd, "XPPen digitizer", builtIn = true))
        assertEquals(true, penTabletDevice(0x28bd, "XPPen digitizer", builtIn = false))
        // its finger (and an unknown tool) is the pen's tip; its pen's own tool types as ever
        assertEquals(PointerKind.STYLUS, pointerKind(finger, screen, penTablet = true))
        assertEquals(PointerKind.STYLUS, pointerKind(MotionEvent.TOOL_TYPE_UNKNOWN, screen, penTablet = true))
        assertEquals(PointerKind.STYLUS, pointerKind(MotionEvent.TOOL_TYPE_STYLUS, screen, penTablet = true))
        assertEquals(PointerKind.STYLUS_ERASER, pointerKind(MotionEvent.TOOL_TYPE_ERASER, screen, penTablet = true))
        assertEquals(true, isPen(finger, screen, penTablet = true))
        // never a palm, however big its contact reads
        assertEquals(false, palmContact(finger, pointerKind(finger, screen, penTablet = true), 400f, 287f))
        // (a mouse from it stays a mouse; other devices' fingers stay fingers)
        assertEquals(PointerKind.MOUSE, pointerKind(MotionEvent.TOOL_TYPE_MOUSE, InputDevice.SOURCE_MOUSE, penTablet = true))
        assertEquals(PointerKind.FINGER, pointerKind(finger, screen))
        assertEquals(PointerKind.FINGER, pointerKind(finger, screen or InputDevice.SOURCE_STYLUS))
        assertEquals(false, isPen(finger, screen))
    }

    /**
     * A hand resting on the screen never paints: a contact the screen calls a palm (one that tells
     * palms apart names them), at any size, and a finger's 25 mm or more across; a fingertip, a
     * pen's or a mouse's contact never, nor any on a screen that says nothing of a touch's size.
     */
    @Test
    fun a_palm_is_told_by_its_tool_type_or_its_size() {
        val dpi = 287f // a Galaxy Tab S6's
        val mm = { size: Float -> size / 25.4f * dpi }
        // the screen's own word, whatever the size (none, a fingertip's)
        assertEquals(true, palmContact(TOOL_TYPE_PALM, PointerKind.FINGER, 0f, dpi))
        assertEquals(true, palmContact(TOOL_TYPE_PALM, PointerKind.FINGER, mm(10f), dpi))
        // a finger's by its size: a fingertip and a flat thumb not, the side of a hand yes
        assertEquals(false, palmContact(MotionEvent.TOOL_TYPE_FINGER, PointerKind.FINGER, mm(10f), dpi))
        assertEquals(false, palmContact(MotionEvent.TOOL_TYPE_FINGER, PointerKind.FINGER, mm(19f), dpi))
        assertEquals(true, palmContact(MotionEvent.TOOL_TYPE_FINGER, PointerKind.FINGER, mm(25f), dpi))
        assertEquals(true, palmContact(MotionEvent.TOOL_TYPE_FINGER, PointerKind.FINGER, mm(40f), dpi))
        // a screen that gives no size, or no dpi: no palm by size
        assertEquals(false, palmContact(MotionEvent.TOOL_TYPE_FINGER, PointerKind.FINGER, 0f, dpi))
        assertEquals(false, palmContact(MotionEvent.TOOL_TYPE_FINGER, PointerKind.FINGER, mm(40f), 0f))
        assertEquals(false, palmContact(MotionEvent.TOOL_TYPE_FINGER, PointerKind.FINGER, Float.NaN, dpi))
        // a pen's or a mouse's, however big its contact reads
        assertEquals(false, palmContact(MotionEvent.TOOL_TYPE_STYLUS, PointerKind.STYLUS, mm(40f), dpi))
        assertEquals(false, palmContact(MotionEvent.TOOL_TYPE_MOUSE, PointerKind.MOUSE, mm(40f), dpi))
    }

    @Test
    fun a_pen_with_no_tool_type_hovers_and_has_its_buttons_heard() {
        val pen = InputDevice.SOURCE_TOUCHSCREEN or InputDevice.SOURCE_STYLUS
        assertEquals(true, isPen(MotionEvent.TOOL_TYPE_UNKNOWN, pen))
        assertEquals(true, isPen(MotionEvent.TOOL_TYPE_ERASER, InputDevice.SOURCE_TOUCHSCREEN))
        assertEquals(false, isPen(MotionEvent.TOOL_TYPE_UNKNOWN, InputDevice.SOURCE_TOUCHSCREEN))
        assertEquals(false, isPen(MotionEvent.TOOL_TYPE_FINGER, pen))
        assertEquals(false, isPen(MotionEvent.TOOL_TYPE_MOUSE, InputDevice.SOURCE_MOUSE))
        // its first button held over the canvas and let go: one press, heard as the pen's
        val buttons = PenButtons()
        val penIn = isPen(MotionEvent.TOOL_TYPE_UNKNOWN, pen)
        assertEquals(FIRST_BUTTON to 0, buttons.next(MotionEvent.BUTTON_STYLUS_PRIMARY, penIn))
        assertEquals(0 to FIRST_BUTTON, buttons.next(0, penIn))
    }

    @Test
    fun a_pen_touching_with_no_button_held_presses_none() {
        // an S Pen's touch, its button state none (or only the touch's own primary bit): no button,
        // so it never switches to the eraser
        val buttons = PenButtons()
        for (state in listOf(0, MotionEvent.BUTTON_PRIMARY)) {
            assertEquals(0 to 0, buttons.next(state, penIn = true, touching = true))
            assertEquals(0 to 0, buttons.next(state, penIn = true, lifting = true))
            assertEquals(0 to 0, buttons.next(state, penIn = true))
        }
    }

    @Test
    fun the_log_tells_what_a_kind_of_pointer_is_and_gives() {
        val pen = InputDevice.SOURCE_TOUCHSCREEN or InputDevice.SOURCE_STYLUS
        assertEquals(
            "a pointer down: device 0000:0000 \"sec_e-pen\", tool unknown, source 0x5002, taken for stylus; " +
                "pressure 0.000 (its device gives 0.00 to 1.00); buttons 0x20; touch 3.5 px",
            pointerFacts("down", "device 0000:0000 \"sec_e-pen\"", MotionEvent.TOOL_TYPE_UNKNOWN, pen, PointerKind.STYLUS, 0f, 0f..1f, MotionEvent.BUTTON_STYLUS_PRIMARY, 3.5f),
        )
        assertEquals(
            "a pointer hovering: no device, tool 9, source 0x1002, taken for finger; pressure 1.000 (its device gives none); buttons 0x0; touch 0.0 px",
            pointerFacts("hovering", "no device", 9, InputDevice.SOURCE_TOUCHSCREEN, PointerKind.FINGER, 1f, null, 0, 0f),
        )
        val told = PointersTold()
        assertEquals(true, told.isNew(3, MotionEvent.TOOL_TYPE_STYLUS, pen))
        assertEquals(false, told.isNew(3, MotionEvent.TOOL_TYPE_STYLUS, pen))
        assertEquals(true, told.isNew(3, MotionEvent.TOOL_TYPE_FINGER, InputDevice.SOURCE_TOUCHSCREEN))
        assertEquals(true, told.isNew(4, MotionEvent.TOOL_TYPE_STYLUS, pen))
    }

    @Test
    fun each_device_s_first_pen_stroke_tells_the_pressures_it_gave() {
        val strokes = PenStrokesTold()
        // a pen that gives no pressure: its first stroke says so
        strokes.began(7)
        assertEquals(true, strokes.summing)
        for (p in listOf(0f, 0f, 0f)) strokes.sample(p)
        assertEquals("the first pen stroke from device 7: 3 samples, pressure 0.000 to 0.000", strokes.lifted())
        // its next strokes aren't summed up, nor told
        strokes.began(7)
        assertEquals(false, strokes.summing)
        strokes.sample(0.5f)
        assertNull(strokes.lifted())
        // another device's first is; one with no samples says so
        strokes.began(9)
        for (p in listOf(0.02f, 0.4f, 0.9f)) strokes.sample(p)
        assertEquals("the first pen stroke from device 9: 3 samples, pressure 0.020 to 0.900", strokes.lifted())
        assertNull(strokes.lifted())
        strokes.began(11)
        assertEquals("the first pen stroke from device 11: no samples", strokes.lifted())
    }
}
