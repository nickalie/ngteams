package com.nickalie.ngteams.ui.compose

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.LineKind
import com.nickalie.ngteams.core.ffi.Mark
import com.nickalie.ngteams.core.ffi.linkAddress
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette

/** A tool of the format bar: a mark, a kind of line, or Link. */
private sealed interface Tool {
    val glyph: ImageVector
    val words: Int
    val tag: String

    data class Marks(
        val mark: Mark,
        override val glyph: ImageVector,
        override val words: Int,
    ) : Tool {
        override val tag get() = "format-${mark.name.lowercase()}"
    }

    data class Lines(
        val kind: LineKind,
        override val glyph: ImageVector,
        override val words: Int,
        override val tag: String,
    ) : Tool

    data object Link : Tool {
        override val glyph get() = Glyphs.Link
        override val words get() = R.string.compose_link
        override val tag get() = "format-link"
    }
}

/** The desktop's tools that the phone has, in the desktop bar's order. */
private val TOOLS: List<Tool> =
    listOf(
        Tool.Marks(Mark.BOLD, Glyphs.Bold, R.string.compose_bold),
        Tool.Marks(Mark.ITALIC, Glyphs.Italic, R.string.compose_italic),
        Tool.Marks(Mark.UNDERLINE, Glyphs.Underline, R.string.compose_underline),
        Tool.Marks(Mark.STRIKE, Glyphs.Strikethrough, R.string.compose_strike),
        Tool.Lines(LineKind.BULLET, Glyphs.List, R.string.compose_bullets, "format-bullets"),
        Tool.Lines(LineKind.NUMBERED, Glyphs.ListOrdered, R.string.compose_numbers, "format-numbers"),
        Tool.Lines(LineKind.QUOTE, Glyphs.Quote, R.string.compose_quote, "format-quote"),
        Tool.Link,
        Tool.Marks(Mark.CODE, Glyphs.SquareCode, R.string.compose_code),
    )

/**
 * The format bar, as the desktop's in its order: the marks on the selection or on what is typed next, the lists and
 * the quote on the lines of the selection, and Link. A tool that is on shows in the brand colour. The bar scrolls
 * where the phone is too narrow for it.
 */
@Composable
internal fun FormatBar(
    state: ComposerState,
    onLink: () -> Unit,
) {
    Row(
        modifier =
            Modifier
                .horizontalScroll(rememberScrollState())
                .padding(horizontal = 4.dp)
                .testTag("format-bar"),
    ) {
        for (tool in TOOLS) {
            val on =
                when (tool) {
                    is Tool.Marks -> state.isOn(tool.mark)
                    is Tool.Lines -> state.isOn(tool.kind)
                    Tool.Link -> false
                }
            FormatTool(tool, on, enabled = !state.held) {
                when (tool) {
                    is Tool.Marks -> state.toggle(tool.mark)
                    is Tool.Lines -> state.toggle(tool.kind)
                    Tool.Link -> onLink()
                }
            }
        }
    }
}

@Composable
private fun FormatTool(
    tool: Tool,
    on: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    IconToggleButton(
        checked = on,
        onCheckedChange = { onClick() },
        enabled = enabled,
        modifier = Modifier.size(40.dp).testTag(tool.tag),
    ) {
        Box(
            modifier =
                Modifier
                    .clip(RoundedCornerShape(4.dp))
                    .background(if (on) colors.primaryContainer else colors.surface)
                    .padding(6.dp),
        ) {
            Icon(
                imageVector = tool.glyph,
                contentDescription = stringResource(tool.words),
                tint = if (on) colors.primary else LocalTeamsPalette.current.mutedForeground,
                modifier = Modifier.size(18.dp).width(18.dp).heightIn(max = 18.dp),
            )
        }
    }
}

/**
 * The desktop's "Insert link": the text to display (the selection, or the link's at the cursor) and the address,
 * made `https://` when it names no scheme. Insert stays off until the address makes a link; Remove link shows on a
 * link.
 */
@Composable
internal fun LinkDialog(
    state: ComposerState,
    onDismiss: () -> Unit,
) {
    val existing = remember { state.linkAt() }
    var text by remember { mutableStateOf(state.linkText()) }
    var address by remember { mutableStateOf(existing?.href.orEmpty()) }
    val href = remember(address) { linkAddress(address) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.compose_link)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                LinkField(text, R.string.compose_link_text, "link-text") { text = it }
                LinkField(address, R.string.compose_link_address, "link-address") { address = it }
            }
        },
        confirmButton = {
            TextButton(
                onClick = {
                    href?.let { state.link(text, it) }
                    onDismiss()
                },
                enabled = href != null && !state.held,
                modifier = Modifier.testTag("link-insert"),
            ) {
                Text(stringResource(R.string.compose_link_insert))
            }
        },
        dismissButton = {
            Row {
                if (existing != null) {
                    TextButton(
                        onClick = {
                            state.unlink()
                            onDismiss()
                        },
                        enabled = !state.held,
                        modifier = Modifier.testTag("link-remove"),
                    ) {
                        Text(stringResource(R.string.compose_link_remove))
                    }
                }
                TextButton(onClick = onDismiss, modifier = Modifier.testTag("link-cancel")) {
                    Text(stringResource(R.string.compose_link_cancel))
                }
            }
        },
        containerColor = MaterialTheme.colorScheme.surface,
        modifier = Modifier.testTag("link-dialog"),
    )
}

@Composable
private fun LinkField(
    value: String,
    label: Int,
    tag: String,
    onChange: (String) -> Unit,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onChange,
        label = { Text(stringResource(label)) },
        singleLine = true,
        modifier = Modifier.fillMaxWidth().testTag(tag),
    )
}
