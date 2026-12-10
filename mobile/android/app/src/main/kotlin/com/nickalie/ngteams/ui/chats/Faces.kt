package com.nickalie.ngteams.ui.chats

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.ChatKind
import com.nickalie.ngteams.core.ffi.Face
import com.nickalie.ngteams.core.ffi.Presence
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette

/** The desktop's colours of a face's initials (`teams_ui::chat_list::initials_colour`): its tint and its ink. */
private val LightFaces =
    listOf(
        0xFFF6D1D5 to 0xFFA4262C,
        0xFFFDE7D3 to 0xFF8E562E,
        0xFFD6E5F6 to 0xFF004E8C,
        0xFFD9ECD4 to 0xFF286E2C,
        0xFFE4DCF2 to 0xFF5C2E91,
        0xFFF7E5C2 to 0xFF805C00,
    )

/** The same hues on a dark theme: a deep tint, the initials light. */
private val DarkFaces =
    listOf(
        0xFF4A2A2E to 0xFFF1A6AD,
        0xFF493324 to 0xFFF3BD8F,
        0xFF1F3550 to 0xFF9CC8F5,
        0xFF24402A to 0xFFA6DB9F,
        0xFF372A4F to 0xFFC9B1F2,
        0xFF45391C to 0xFFE9CF7D,
    )

/** The desktop's presence colours (`teams_ui::presence`). */
private val Green = Color(0xFF6BB700)
private val Red = Color(0xFFC4314B)
private val Amber = Color(0xFFFFAA44)
private val Grey = Color(0xFF8A8886)

/** The initials against the avatar's size: one face's, and the one initial of a group chat's half. */
private const val INITIALS_SCALE = 0.36f
private const val HALF_SCALE = 0.3f

/** The badge against the avatar's size, and its mark against the badge's. */
private const val BADGE_SCALE = 0.4f
private const val MARK_SCALE = 0.55f

/** Teams' red of an unread badge and of a destructive action (`teams_theme::DANGER`). */
val Danger = Color(0xFFC4314B)

private fun faceColours(
    face: Face,
    dark: Boolean,
): Pair<Color, Color> {
    val (tint, ink) = (if (dark) DarkFaces else LightFaces)[face.colour.toInt() % LightFaces.size]
    return Color(tint) to Color(ink)
}

/**
 * The avatar of a chat or a person, [size] across: one face's initials (a blank face without them), a bot's head, a
 * group chat's two faces half each, or a meeting chat's calendar; with the [presence] badge on its corner when it is
 * known. A [muted] chat shows Teams' crossed-out bell and no presence, as the desktop's row and header do.
 */
@Composable
fun Avatar(
    faces: List<Face>,
    size: Dp,
    modifier: Modifier = Modifier,
    kind: ChatKind = ChatKind.ONE_TO_ONE,
    presence: Presence = Presence.UNKNOWN,
    muted: Boolean = false,
) {
    Box(modifier = modifier.size(size)) {
        val dark = LocalTeamsPalette.current.dark
        val shape = Modifier.size(size).clip(CircleShape)
        val colours = MaterialTheme.colorScheme
        when {
            muted -> {
                GlyphFace(
                    Glyphs.BellOff,
                    colours.surfaceVariant to LocalTeamsPalette.current.mutedForeground,
                    size,
                    shape.testTag("avatar-muted"),
                )
            }

            kind == ChatKind.MEETING || faces.isEmpty() -> {
                GlyphFace(Glyphs.Calendar, colours.primaryContainer to colours.primary, size, shape)
            }

            // the desktop's bot face: its head on the hover grey
            faces.size == 1 && faces[0].bot -> {
                GlyphFace(
                    Glyphs.Bot,
                    colours.surfaceVariant to colours.onSurfaceVariant,
                    size,
                    shape.testTag("avatar-bot"),
                )
            }

            faces.size >= 2 -> {
                Row(modifier = shape) {
                    Half(faces[0], dark, size)
                    Box(Modifier.width(1.dp).fillMaxHeight().background(colours.background))
                    Half(faces[1], dark, size)
                }
            }

            else -> {
                OneFace(faces[0], dark, size, shape)
            }
        }
        if (!muted) PresenceBadge(presence, size * BADGE_SCALE, Modifier.align(Alignment.BottomEnd))
    }
}

/** A glyph in the middle of an avatar: its [colours] are the fill and the glyph's tint. */
@Composable
private fun GlyphFace(
    glyph: ImageVector,
    colours: Pair<Color, Color>,
    size: Dp,
    modifier: Modifier = Modifier,
) {
    Box(modifier = modifier.background(colours.first), contentAlignment = Alignment.Center) {
        Icon(imageVector = glyph, contentDescription = null, tint = colours.second, modifier = Modifier.size(size / 2))
    }
}

/** One face: its initials on its colour, else a blank face. */
@Composable
private fun OneFace(
    face: Face,
    dark: Boolean,
    size: Dp,
    modifier: Modifier = Modifier,
) {
    val (tint, ink) = faceColours(face, dark)
    Box(modifier = modifier.background(tint), contentAlignment = Alignment.Center) {
        if (face.initials.isEmpty()) {
            Icon(
                imageVector = Glyphs.UserRound,
                contentDescription = null,
                tint = ink,
                modifier = Modifier.size(size / 2).testTag("avatar-blank"),
            )
        } else {
            Text(
                text = face.initials,
                color = ink,
                fontWeight = FontWeight.SemiBold,
                fontSize = (size.value * INITIALS_SCALE).sp,
            )
        }
    }
}

/** Half of a group chat's avatar: the initial of one face, else a blank face. */
@Composable
private fun Half(
    face: Face,
    dark: Boolean,
    size: Dp,
    modifier: Modifier = Modifier,
) {
    val (tint, ink) = faceColours(face, dark)
    Box(
        modifier = modifier.width((size - 1.dp) / 2).fillMaxHeight().background(tint),
        contentAlignment = Alignment.Center,
    ) {
        if (face.initials.isEmpty()) {
            Icon(
                imageVector = Glyphs.UserRound,
                contentDescription = null,
                tint = ink,
                modifier = Modifier.size(size * HALF_SCALE).testTag("avatar-half-blank"),
            )
        } else {
            Text(
                text = face.initials.take(1),
                color = ink,
                fontWeight = FontWeight.SemiBold,
                fontSize = (size.value * HALF_SCALE).sp,
            )
        }
    }
}

/**
 * Teams' presence badge (`teams_ui::presence_badge`): the state's colour with its mark (a check for available, a
 * clock for away and be right back, a bar for do not disturb, busy plain), offline a hollow grey ring with a grey
 * cross; ringed in the background. Nothing while the presence is not known.
 */
@Composable
fun PresenceBadge(
    presence: Presence,
    size: Dp,
    modifier: Modifier = Modifier,
) {
    val fill = presenceFill(presence) ?: return
    val mark = presenceMark(presence)
    val background = MaterialTheme.colorScheme.background
    val label = stringResource(presenceLabel(presence))
    val offline = presence == Presence.OFFLINE
    Box(
        modifier =
            modifier
                .size(size)
                .clip(CircleShape)
                .background(background)
                .padding(2.dp)
                .clip(CircleShape)
                .background(if (offline) background else fill)
                .then(if (offline) Modifier.border(1.5.dp, fill, CircleShape) else Modifier)
                .semantics { contentDescription = label }
                .testTag("presence-${presence.name.lowercase()}"),
        contentAlignment = Alignment.Center,
    ) {
        mark?.let {
            Icon(
                imageVector = it,
                contentDescription = null,
                tint = if (offline) fill else background,
                modifier = Modifier.size(size * MARK_SCALE),
            )
        }
    }
}

private fun presenceFill(presence: Presence): Color? =
    when (presence) {
        Presence.AVAILABLE -> Green
        Presence.BUSY, Presence.DO_NOT_DISTURB -> Red
        Presence.AWAY, Presence.BE_RIGHT_BACK -> Amber
        Presence.OFFLINE -> Grey
        Presence.UNKNOWN -> null
    }

private fun presenceMark(presence: Presence) =
    when (presence) {
        Presence.AVAILABLE -> Glyphs.Check
        Presence.AWAY, Presence.BE_RIGHT_BACK -> Glyphs.Clock
        Presence.DO_NOT_DISTURB -> Glyphs.Minus
        Presence.OFFLINE -> Glyphs.X
        Presence.BUSY, Presence.UNKNOWN -> null
    }

/** The words of a presence, as the desktop's badge names it. */
fun presenceLabel(presence: Presence): Int =
    when (presence) {
        Presence.AVAILABLE -> R.string.presence_available
        Presence.BUSY -> R.string.presence_busy
        Presence.DO_NOT_DISTURB -> R.string.presence_do_not_disturb
        Presence.AWAY -> R.string.presence_away
        Presence.BE_RIGHT_BACK -> R.string.presence_be_right_back
        Presence.OFFLINE -> R.string.presence_offline
        Presence.UNKNOWN -> R.string.presence_unknown
    }
