package io.github.artcraftandroid.procraft

import org.junit.Assert.assertEquals
import org.junit.Test

class DeviceWatchTest {
    /** The thermal states go in the log by name and number. */
    @Test
    fun thermalStatesAreSaidByNameAndNumber() {
        assertEquals("severe (3)", thermalSaid(3))
        assertEquals("unknown (9)", thermalSaid(9))
    }

    /** An input device says its maker's numbers, its kinds and axes; an external one's name (its owner's to give) is left out. */
    @Test
    fun anInputDeviceSaysWhatItIsAndAnExternalOneNoName() {
        assertEquals(
            "\"sec_e-pen\" 0000:0000, stylus (sources 0x4002), pressure, tilt",
            inputDeviceSaid("sec_e-pen", 0, 0, 0x4002, pressure = true, tilt = true, external = false),
        )
        assertEquals(
            "256c:006e, stylus+mouse (sources 0x6002), pressure, external",
            inputDeviceSaid(null, 0x256c, 0x6e, 0x6002, pressure = true, tilt = false, external = true),
        )
    }

    /** The settings changed say their numbers and switches, sorted; text (names, paths) and odd keys are left out. */
    @Test
    fun theSettingsChangedSayNumbersAndSwitchesOnly() {
        val said = settingsSaid(
            listOf(
                "interface.size" to 1.25f,
                "gestures.left_hand" to true,
                "interface.last_folder" to "/storage/emulated/0/Joe",
                "interface.name with space" to 3,
                "gestures.hold_ms" to 350L,
            ),
        )
        assertEquals("gestures.hold_ms=350, gestures.left_hand=true, interface.size=1.25", said)
        assertEquals("none", settingsSaid(emptyList()))
    }
}
