package io.github.artcraftandroid.procraft.canvas

import android.annotation.SuppressLint
import android.content.Context
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import io.github.artcraftandroid.procraft.AppLog
import io.github.artcraftandroid.procraft.core.CanvasSession
import io.github.artcraftandroid.procraft.core.MobileException
import io.github.artcraftandroid.procraft.core.PenSample
import io.github.artcraftandroid.procraft.core.PointerKind

/** How often (ms) the pad is asked whether it has drawn yet, and for how long at most. */
private const val PAD_POLL_MS = 32L
private const val PAD_POLL_LIMIT_MS = 4000L

/** What a pointer landing on the drawing pad does (see [padLanding]). */
internal enum class PadLanding { BEGINS, TAKES_OVER, IGNORED }

/**
 * What a pointer landing on the drawing pad does, a stroke already on it ([drawing], a pen's:
 * [byPen]) or not, the pointer a pen's ([pen]): with none it begins one; a pen on a finger's stroke
 * (a hand resting as the pen comes down) takes the pad over, the finger's stroke undone; anything
 * else waits for the stroke to lift. (Only the first pointer down ever drew: a pen coming down
 * while a hand rested on the pad drew nothing, #470.)
 */
internal fun padLanding(drawing: Boolean, byPen: Boolean, pen: Boolean): PadLanding = when {
    !drawing -> PadLanding.BEGINS
    pen && !byPen -> PadLanding.TAKES_OVER
    else -> PadLanding.IGNORED
}

/**
 * The pad a pad view's surface going away lets go of: the one it gave its surface to ([attachedTo]),
 * while that is still the studio's pad ([current]) and its window is still this view's ([holder] is
 * [view]); none otherwise. (A closed studio's pad let its window go itself, and a view going after
 * another took the pad over let that one's window go, the pad frozen on its last frame: #515.)
 */
internal fun <T : Any> padToDetach(attachedTo: T?, current: T?, holder: Any?, view: Any): T? =
    attachedTo?.takeIf { it === current && holder === view }

/**
 * The brush studio's drawing pad: a small canvas of its own, as big as the view, painted with the
 * brush being edited. Pen and finger both paint, one stroke at a time; there are no gestures. A
 * palm never paints, and one the system takes back is undone.
 */
class PadSurfaceView(context: Context, private val vm: CanvasViewModel) : SurfaceView(context), SurfaceHolder.Callback {
    /** The pad this view gave its surface to, while it has it; [token] stands for this view in [CanvasViewModel.padHolder]. */
    private var attachedTo: CanvasSession? = null
    private val token = Any()

    /** The pointer drawing the pad's stroke (-1: none), and whether it is a pen. */
    private var strokePointer = -1
    private var strokeByPen = false

    /** Contacts the screen says are palms, or too big for a fingertip (see [palmContact]). */
    private val palms = mutableSetOf<Int>()

    private fun isPalm(e: MotionEvent, i: Int): Boolean =
        palmContact(e.getToolType(i), pointerKindOf(e, i), e.getTouchMajor(i), resources.displayMetrics.xdpi)

    init {
        // over the canvas's own surface, under the studio's controls
        setZOrderMediaOverlay(true)
        holder.addCallback(this)
    }

    override fun surfaceCreated(holder: SurfaceHolder) = Unit

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        val pad = vm.pad ?: CanvasSession(width.toUInt(), height.toUInt()).also { vm.startPad(it) }
        if (attachedTo === pad && vm.padHolder === token) {
            pad.resizeWindow(width.toUInt(), height.toUInt())
            return
        }
        val id = NativeWindows.acquire(holder.surface)
        if (id == 0L) return
        try {
            pad.attachWindow(id.toULong(), width.toUInt(), height.toUInt())
            pad.setDisplayScale(resources.displayMetrics.density * vm.interfaceShown)
            attachedTo = pad
            vm.padHolder = token
            // uncovered once it has drawn a frame of its own
            uncoverWhenDrawn(pad)
        } catch (e: MobileException) {
            NativeWindows.release(id)
            AppLog.e("ProCraft", "attaching the pad", e)
        }
    }

    /**
     * Once the pad has presented a frame (or after a while regardless), draws its sample scribble,
     * and uncovers it (see [CanvasViewModel.padShown]) a poll later, the scribble drawn.
     */
    private fun uncoverWhenDrawn(pad: CanvasSession, waited: Long = 0L, scribbled: Boolean = false) {
        if (vm.pad !== pad) return
        if (scribbled) {
            vm.padShown = true
            return
        }
        if (waited >= PAD_POLL_LIMIT_MS || runCatching { pad.info().frames > 0uL }.getOrDefault(true)) {
            vm.padReady(pad)
            postDelayed({ uncoverWhenDrawn(pad, waited, scribbled = true) }, PAD_POLL_MS)
            return
        }
        postDelayed({ uncoverWhenDrawn(pad, waited + PAD_POLL_MS) }, PAD_POLL_MS)
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        val pad = padToDetach(attachedTo, vm.pad, vm.padHolder, token)
        if (pad != null) {
            pad.detachWindow()
            vm.padHolder = null
        } else if (attachedTo != null && attachedTo === vm.pad) {
            AppLog.i("ProCraft", "pad surface gone after another view took the pad: its window kept")
        }
        attachedTo = null
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(e: MotionEvent): Boolean {
        val pad = vm.pad ?: return true
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                val i = e.actionIndex
                if (e.actionMasked == MotionEvent.ACTION_DOWN) {
                    requestUnbufferedDispatch(e)
                    strokePointer = -1
                    palms.clear()
                }
                if (isPalm(e, i)) {
                    palms += e.getPointerId(i)
                    return true
                }
                val kind = pointerKindOf(e, i)
                val pen = kind == PointerKind.STYLUS || kind == PointerKind.STYLUS_ERASER
                when (padLanding(strokePointer >= 0, strokeByPen, pen)) {
                    PadLanding.IGNORED -> return true
                    PadLanding.TAKES_OVER -> pad.strokeCancel()
                    PadLanding.BEGINS -> Unit
                }
                vm.padMenuOpen = false
                strokePointer = e.getPointerId(i)
                strokeByPen = pen
                // the first stroke of one's own takes the sample scribble's place
                pad.beginOwnStroke()
                if (pen) pad.setPenTiltKnown(tiltKnown(e))
                pad.strokeBegin(kind, samples(e, i))
            }
            MotionEvent.ACTION_MOVE -> {
                val i = e.findPointerIndex(strokePointer)
                // a contact that has grown into a palm paints no more: its stroke is undone
                if (i >= 0 && isPalm(e, i)) {
                    palms += strokePointer
                    strokePointer = -1
                    pad.strokeCancel()
                } else if (i >= 0) {
                    pad.strokeAdd(samples(e, i))
                }
            }
            MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP -> {
                val i = e.actionIndex
                val id = e.getPointerId(i)
                palms -= id
                if (id == strokePointer) {
                    strokePointer = -1
                    // the system took the pointer back (a palm): undone, not kept
                    if (e.flags and MotionEvent.FLAG_CANCELED != 0) pad.strokeCancel() else pad.strokeEnd(samples(e, i))
                }
            }
            MotionEvent.ACTION_CANCEL -> {
                if (strokePointer >= 0) pad.strokeCancel()
                strokePointer = -1
                palms.clear()
            }
        }
        return true
    }

    private fun samples(e: MotionEvent, i: Int): List<PenSample> {
        val out = ArrayList<PenSample>(e.historySize + 1)
        for (h in 0 until e.historySize) {
            out += PenSample(
                e.getHistoricalX(i, h),
                e.getHistoricalY(i, h),
                e.getHistoricalPressure(i, h),
                penLean(e.getHistoricalAxisValue(MotionEvent.AXIS_TILT, i, h), e.getHistoricalOrientation(i, h)),
                e.getHistoricalOrientation(i, h),
                e.getHistoricalEventTime(h).toDouble(),
            )
        }
        out += PenSample(e.getX(i), e.getY(i), e.getPressure(i), penLean(e.getAxisValue(MotionEvent.AXIS_TILT, i), e.getOrientation(i)), e.getOrientation(i), e.eventTime.toDouble())
        return out
    }
}
