package io.github.artcraftandroid.procraft

import android.app.Application
import android.content.res.Configuration
import io.github.artcraftandroid.procraft.core.configureAppLanguage

class ProCraftApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        updateLanguage(resources.configuration)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        updateLanguage(newConfig)
    }
}

private var preferred = emptyList<String>()
@Volatile private var messages = emptyMap<String, String>()
private val slot = Regex("\\{([0-9]+)}")

internal fun updateLanguage(configuration: Configuration) {
    val locales = configuration.locales
    val tags = List(locales.size()) { locales[it].toLanguageTag() }
    if (tags == preferred) return
    messages = configureAppLanguage(tags)
    preferred = tags
}

internal fun tr(source: String): String = messages[source] ?: source

internal fun message(source: String): String = source

internal fun tr(source: String, vararg args: Any?): String =
    slot.replace(tr(source)) { match ->
        val index = match.groupValues[1].toIntOrNull()
        if (index != null && index < args.size) args[index].toString() else match.value
    }
