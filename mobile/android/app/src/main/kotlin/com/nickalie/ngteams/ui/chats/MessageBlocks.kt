package com.nickalie.ngteams.ui.chats

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.Block
import com.nickalie.ngteams.core.ffi.Cell
import com.nickalie.ngteams.core.ffi.Mark
import com.nickalie.ngteams.core.ffi.Span
import com.nickalie.ngteams.core.ffi.TextSize
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette

private val QuoteStep = 12.dp
private val IndentStep = 16.dp
internal val PictureMax = 280.dp

/** A picture without a given size is drawn at this width to height. */
private const val PICTURE_RATIO = 4f / 3f

/** The editor's Small and Large sizes against the body text. */
private val SmallText = 0.8.em
private val LargeText = 1.4.em

/** The heading levels drawn large; the ones up to [MEDIUM_HEADING] medium; the rest small. */
private const val LARGE_HEADING = 2
private const val MEDIUM_HEADING = 4

/** The alpha of a colour of `0xRRGGBB`. */
private const val OPAQUE = 0xFF000000

/** The colours that a message's text takes from the theme. */
private class Ink(
    val text: Color,
    val muted: Color,
    val link: Color,
    val mention: Color,
    val code: Color,
)

/**
 * A message's text as the facade made it flat (`teams_mobile::rich`): lines of styled spans, pictures through
 * [pictures], blocks of code, rules, tables and the tops of quotes. A block in a quote is drawn beside the quote's
 * bar, one step in for each level.
 */
@Composable
fun MessageBlocks(
    blocks: List<Block>,
    pictures: Pictures,
    modifier: Modifier = Modifier,
) {
    val palette = LocalTeamsPalette.current
    val colors = MaterialTheme.colorScheme
    val ink =
        Ink(
            text = colors.onSurface,
            muted = palette.mutedForeground,
            link = colors.primary,
            mention = palette.mention,
            code = colors.surfaceVariant,
        )
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        for (block in blocks) {
            Box(modifier = Modifier.quoted(block.quote(), palette.mutedForeground)) {
                Block(block, ink, pictures)
            }
        }
    }
}

@Composable
private fun Block(
    block: Block,
    ink: Ink,
    pictures: Pictures,
) {
    when (block) {
        is Block.Text -> {
            TextLine(block, ink)
        }

        is Block.Picture -> {
            Picture(block, pictures)
        }

        is Block.Code -> {
            Text(
                text = block.text,
                style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                color = ink.text,
                modifier =
                    Modifier
                        .clip(MaterialTheme.shapes.small)
                        .background(ink.code)
                        .horizontalScroll(rememberScrollState())
                        .padding(8.dp)
                        .testTag("rich-code"),
            )
        }

        is Block.Rule -> {
            HorizontalDivider(color = MaterialTheme.colorScheme.outline)
        }

        is Block.Table -> {
            Table(block.rows, ink)
        }

        is Block.QuoteHeader -> {
            QuoteHeader(block, ink)
        }
    }
}

@Composable
private fun TextLine(
    block: Block.Text,
    ink: Ink,
) {
    val level = block.heading.toInt()
    val base =
        when {
            level == 0 -> MaterialTheme.typography.bodyMedium
            level <= LARGE_HEADING -> MaterialTheme.typography.titleLarge
            level <= MEDIUM_HEADING -> MaterialTheme.typography.titleMedium
            else -> MaterialTheme.typography.titleSmall
        }
    val style = if (block.heading > 0u) base.copy(fontWeight = FontWeight.SemiBold) else base
    val depth = block.list.toInt()
    val start = IndentStep * block.indent.toInt() + IndentStep * (depth - 1).coerceAtLeast(0)
    Row(modifier = Modifier.padding(start = start).testTag("rich-line")) {
        block.mark?.let { Text(text = it, style = style, color = ink.text, modifier = Modifier.padding(end = 6.dp)) }
        Text(text = annotated(block.spans, ink), style = style, color = ink.text)
    }
}

/** [spans] with their marks, colours, sizes, links and mentions. */
private fun annotated(
    spans: List<Span>,
    ink: Ink,
): AnnotatedString =
    buildAnnotatedString {
        for (span in spans) {
            val style = spanStyle(span, ink)
            val link = span.link
            if (link == null) {
                withStyle(style) { append(span.text) }
            } else {
                withLink(LinkAnnotation.Url(link, TextLinkStyles(style.merge(SpanStyle(color = ink.link))))) {
                    append(span.text)
                }
            }
        }
    }

private fun spanStyle(
    span: Span,
    ink: Ink,
): SpanStyle {
    val decorations =
        listOfNotNull(
            TextDecoration.Underline.takeIf { Mark.UNDERLINE in span.marks || span.link != null },
            TextDecoration.LineThrough.takeIf { Mark.STRIKE in span.marks },
        )
    val mentioned = if (span.mention) ink.mention else Color.Unspecified
    val rgb = { value: UInt -> Color(OPAQUE or value.toLong()) }
    return SpanStyle(
        color = span.color?.let(rgb) ?: mentioned,
        background = span.highlight?.let(rgb) ?: Color.Unspecified,
        fontWeight = FontWeight.SemiBold.takeIf { Mark.BOLD in span.marks || span.mention },
        fontStyle = FontStyle.Italic.takeIf { Mark.ITALIC in span.marks },
        fontFamily = FontFamily.Monospace.takeIf { Mark.CODE in span.marks },
        textDecoration = decorations.takeIf { it.isNotEmpty() }?.let(TextDecoration::combine),
        fontSize = span.size.unit,
    )
}

/** The size of a span's text against the body text. */
private val TextSize.unit: TextUnit
    get() =
        when (this) {
            TextSize.SMALL -> SmallText
            TextSize.LARGE -> LargeText
            TextSize.NORMAL -> TextUnit.Unspecified
        }

/** A message's picture: its given size (at most [PictureMax] wide), read through [pictures]. */
@Composable
private fun Picture(
    block: Block.Picture,
    pictures: Pictures,
) {
    var loaded: Loaded? by remember(block.src) { mutableStateOf(pictures.kept(block.src)?.let(Loaded::Shown)) }
    LaunchedEffect(block.src) { if (loaded == null) loaded = pictures.load(block.src) }
    val ratio =
        if (block.width > 0u && block.height > 0u) block.width.toFloat() / block.height.toFloat() else PICTURE_RATIO
    val width =
        if (block.width > 0u) {
            block.width
                .toInt()
                .dp
                .coerceAtMost(PictureMax)
        } else {
            PictureMax
        }
    val shape = MaterialTheme.shapes.medium
    val frame =
        Modifier
            .widthIn(max = width)
            .fillMaxWidth()
            .aspectRatio(ratio)
            .clip(shape)
    when (val shown = loaded) {
        is Loaded.Shown -> {
            Image(
                bitmap = shown.bitmap,
                contentDescription = block.alt,
                contentScale = ContentScale.Fit,
                modifier = frame.testTag("rich-picture"),
            )
        }

        else -> {
            Box(
                modifier =
                    frame
                        .background(MaterialTheme.colorScheme.surfaceVariant)
                        .testTag(if (shown == null) "rich-picture-loading" else "rich-picture-missing"),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Glyphs.Image,
                    contentDescription = block.alt ?: stringResource(R.string.chat_picture),
                    tint = LocalTeamsPalette.current.mutedForeground,
                    modifier = Modifier.size(32.dp),
                )
            }
        }
    }
}

@Composable
private fun Table(
    rows: List<List<Cell>>,
    ink: Ink,
) {
    val border = MaterialTheme.colorScheme.outline
    Column(
        modifier =
            Modifier
                .horizontalScroll(rememberScrollState())
                .border(1.dp, border)
                .testTag("rich-table"),
    ) {
        for (row in rows) {
            Row {
                for (cell in row) {
                    val text = annotated(cell.spans, ink)
                    Text(
                        text = text,
                        style =
                            MaterialTheme.typography.bodySmall.merge(
                                TextStyle(fontWeight = if (cell.header) FontWeight.SemiBold else null),
                            ),
                        color = ink.text,
                        modifier = Modifier.border(0.5.dp, border).widthIn(min = 64.dp, max = 220.dp).padding(6.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun QuoteHeader(
    block: Block.QuoteHeader,
    ink: Ink,
) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.testTag("rich-quote-header")) {
        if (block.forwarded) {
            Text(
                text = stringResource(R.string.chat_forwarded),
                style = MaterialTheme.typography.labelMedium,
                color = ink.muted,
            )
        }
        block.name?.let {
            Text(
                text = it,
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.SemiBold,
                color = ink.text,
            )
        }
        block.time?.let { Text(text = it, style = MaterialTheme.typography.labelMedium, color = ink.muted) }
    }
}

/** How deep in quotes a block is. */
private fun Block.quote(): Int =
    when (this) {
        is Block.Text -> quote
        is Block.Picture -> quote
        is Block.Code -> quote
        is Block.Rule -> quote
        is Block.Table -> quote
        is Block.QuoteHeader -> quote
    }.toInt()

/** A block [depth] quotes deep: a bar at each level's edge, the block one step in for each. */
private fun Modifier.quoted(
    depth: Int,
    bar: Color,
): Modifier {
    if (depth == 0) return this
    return drawBehind {
        val step = QuoteStep.toPx()
        for (level in 0 until depth) {
            val x = step * level + 1.5.dp.toPx()
            drawLine(bar, Offset(x, 0f), Offset(x, size.height), strokeWidth = 3.dp.toPx())
        }
    }.padding(start = QuoteStep * depth)
}
