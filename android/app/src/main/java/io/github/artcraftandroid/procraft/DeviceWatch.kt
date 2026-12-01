package io.github.artcraftandroid.procraft

import android.app.Activity
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.display.DisplayManager
import android.hardware.input.InputManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.view.Display
import android.view.InputDevice
import android.view.MotionEvent
import androidx.core.content.ContextCompat
import io.github.artcraftandroid.procraft.core.logState

/**
 * The device's states around the painting, in the log as the app comes to the front and as each changes (the core
 * tells a state only when it differs from the last told, at most once a while: see its watch_notes): the thermal
 * state (a hot tablet slows its GPU: "it got laggy after a while"), battery saver, each input device (a pen paired
 * mid-session shows), the display (its refresh rate, rotation, HDR and wide colour), the window (multi-window, its
 * size) and the settings changed from their defaults. Nothing here runs per touch or per frame.
 */
@android.annotation.SuppressLint("StaticFieldLeak")
object DeviceWatch {
    /** The preference files whose numbers and switches are the app's settings. */
    private val SETTINGS = listOf("interface", "gestures", "transform")

    /** The application's context while watching (it lives as long as the app: no leak). */
    private var watching: Context? = null
    private val main = Handler(Looper.getMainLooper())

    private val thermal: Any? by lazy {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) PowerManager.OnThermalStatusChangedListener { tellThermal(it) } else null
    }

    private val powerSave = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = tellPowerSave(context)
    }

    private val devices = object : InputManager.InputDeviceListener {
        override fun onInputDeviceAdded(deviceId: Int) = tellDevice(deviceId)
        override fun onInputDeviceChanged(deviceId: Int) = tellDevice(deviceId)
        override fun onInputDeviceRemoved(deviceId: Int) = state("input device $deviceId", "removed")
    }

    private val display = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(displayId: Int) = Unit
        override fun onDisplayRemoved(displayId: Int) = Unit
        override fun onDisplayChanged(displayId: Int) {
            if (displayId == Display.DEFAULT_DISPLAY) watching?.let { tellDisplay(it) }
        }
    }

    /** Watches from now on (the app came to the front), [activity]'s states told as they are now. */
    fun start(activity: Activity) {
        if (watching != null) return
        val context = activity.applicationContext
        watching = context
        val power = context.getSystemService(PowerManager::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && power != null) {
            (thermal as? PowerManager.OnThermalStatusChangedListener)?.let { runCatching { power.addThermalStatusListener(ContextCompat.getMainExecutor(context), it) } }
            tellThermal(power.currentThermalStatus)
        }
        runCatching {
            ContextCompat.registerReceiver(context, powerSave, IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED), ContextCompat.RECEIVER_NOT_EXPORTED)
        }
        tellPowerSave(context)
        context.getSystemService(InputManager::class.java)?.let { input ->
            runCatching { input.registerInputDeviceListener(devices, main) }
            input.inputDeviceIds.forEach { tellDevice(it) }
        }
        context.getSystemService(DisplayManager::class.java)?.registerDisplayListener(display, main)
        tellDisplay(context)
        tellWindow(activity)
        tellSettings(context)
    }

    /** Stops watching (the app went away): what changes meanwhile is told as it comes back. */
    fun stop() {
        val context = watching ?: return
        watching = null
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            (thermal as? PowerManager.OnThermalStatusChangedListener)?.let { listener ->
                runCatching { context.getSystemService(PowerManager::class.java)?.removeThermalStatusListener(listener) }
            }
        }
        runCatching { context.unregisterReceiver(powerSave) }
        runCatching { context.getSystemService(InputManager::class.java)?.unregisterInputDeviceListener(devices) }
        runCatching { context.getSystemService(DisplayManager::class.java)?.unregisterDisplayListener(display) }
    }

    /** The window's state: whether it shares the screen, and its size; told as it changes. */
    fun tellWindow(activity: Activity) {
        val config = activity.resources.configuration
        val shared = if (activity.isInMultiWindowMode) "multi-window" else "full screen"
        state("window", "$shared, ${config.screenWidthDp}×${config.screenHeightDp} dp")
    }

    private fun tellThermal(status: Int) = state("thermal", thermalSaid(status))

    private fun tellPowerSave(context: Context) {
        val on = context.getSystemService(PowerManager::class.java)?.isPowerSaveMode ?: return
        state("battery saver", if (on) "on" else "off")
    }

    private fun tellDevice(id: Int) {
        val device = InputDevice.getDevice(id) ?: return
        if (device.isVirtual) return
        val external = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && device.isExternal
        state("input device $id", inputDeviceSaid(
            // an external device's name may be one its owner gave it: its maker's numbers say what it is
            name = if (external) null else device.name,
            vendor = device.vendorId,
            product = device.productId,
            sources = device.sources,
            pressure = device.getMotionRange(MotionEvent.AXIS_PRESSURE) != null,
            tilt = device.getMotionRange(MotionEvent.AXIS_TILT) != null,
            external = external,
        ))
    }

    private fun tellDisplay(context: Context) {
        val d = context.getSystemService(DisplayManager::class.java)?.getDisplay(Display.DEFAULT_DISPLAY) ?: return
        val mode = d.mode
        val hdr = (if (d.isHdr) ", HDR" else "") + (if (d.isWideColorGamut) ", wide colour" else "")
        state("display", "${mode.physicalWidth}×${mode.physicalHeight} at %.0f Hz, turned %d°$hdr".format(java.util.Locale.ROOT, d.refreshRate, d.rotation * 90))
    }

    /** The settings changed from their defaults: the numbers and switches kept (names and paths left out). */
    private fun tellSettings(context: Context) {
        val all = SETTINGS.flatMap { file ->
            context.getSharedPreferences(file, Context.MODE_PRIVATE).all.map { (key, value) -> "$file.$key" to value }
        }
        state("settings changed", settingsSaid(all))
    }

    private fun state(kind: String, value: String) {
        runCatching { logState(kind, value) }
    }
}

/** What the system's thermal [status] says, by its name and number. */
internal fun thermalSaid(status: Int): String = when (status) {
    0 -> "none"
    1 -> "light"
    2 -> "moderate"
    3 -> "severe"
    4 -> "critical"
    5 -> "emergency"
    6 -> "shutdown"
    else -> "unknown"
} + " ($status)"

/** What an input device is, for the log: its name (none for one whose owner may have named it), maker's numbers, sources and axes. */
internal fun inputDeviceSaid(name: String?, vendor: Int, product: Int, sources: Int, pressure: Boolean, tilt: Boolean, external: Boolean): String {
    val kinds = listOf(
        InputDevice.SOURCE_STYLUS to "stylus",
        InputDevice.SOURCE_TOUCHSCREEN to "touchscreen",
        InputDevice.SOURCE_MOUSE to "mouse",
        InputDevice.SOURCE_TOUCHPAD to "touchpad",
        InputDevice.SOURCE_KEYBOARD to "keys",
    ).filter { (bits, _) -> (sources and bits) == bits }.joinToString("+") { it.second }.ifEmpty { "other" }
    val named = name?.let { "\"$it\" " } ?: ""
    return "$named%04x:%04x, %s (sources 0x%x)%s%s%s".format(
        java.util.Locale.ROOT, vendor, product, kinds, sources,
        if (pressure) ", pressure" else "", if (tilt) ", tilt" else "", if (external) ", external" else "",
    )
}

/**
 * The settings changed from their defaults, as `file.key=value` (keys sorted): numbers and switches only, so no name,
 * path or text of the person's goes in. The files hold only what was changed.
 */
internal fun settingsSaid(entries: List<Pair<String, Any?>>): String {
    val said = entries.mapNotNull { (key, value) ->
        if (!key.all { it.isLetterOrDigit() || it == '_' || it == '.' } || key.length > 48) return@mapNotNull null
        when (value) {
            is Boolean, is Int, is Long -> "$key=$value"
            is Float -> "$key=%.3g".format(java.util.Locale.ROOT, value)
            else -> null
        }
    }.sorted()
    return if (said.isEmpty()) "none" else said.joinToString(", ")
}
