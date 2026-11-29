package com.nickalie.ngteams.ui.theme

import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.Color

/** The tokens of a Teams theme that Material 3 has no slot for. */
@Immutable
data class TeamsPalette(
    val key: String,
    val dark: Boolean,
    /** Off (High Contrast): the panes are flat with borders, not shadowed sheets. */
    val depth: Boolean,
    val mutedForeground: Color,
    val brandHover: Color,
    val brandActive: Color,
    val hover: Color,
    val selection: Color,
    val rail: Color,
    val mention: Color,
    val frameStart: Color,
    val frameEnd: Color,
    val onFrame: Color,
    val accent: Color,
    /** The track of an off switch: [mutedForeground], or the foreground where that is below 3:1 to the surface. */
    val offSwitch: Color,
)
