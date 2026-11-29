package com.nickalie.ngteams.ui.theme

import com.nickalie.ngteams.core.ffi.ThemeRecord
import com.nickalie.ngteams.core.ffi.themes

/** The key of the default theme for the light side, as the desktop has it. */
const val LIGHT_KEY = "teams-light"

/** The key of the default theme for the dark side, as the desktop has it. */
const val DARK_KEY = "teams-dark"

/** The default theme of the system mode, from the catalog of the facade. */
fun defaultTheme(systemDark: Boolean): ThemeRecord {
    val key = if (systemDark) DARK_KEY else LIGHT_KEY
    return themes().first { it.key == key }
}
