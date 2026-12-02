package com.guzhengsvt.chatanalyzer

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import java.net.URI
import org.commonmark.ext.gfm.tables.TableBlock
import org.commonmark.ext.gfm.tables.TableCell
import org.commonmark.ext.gfm.tables.TablesExtension
import org.commonmark.node.*
import org.commonmark.parser.Parser

private val parser = Parser.builder().extensions(listOf(TablesExtension.create())).build()
private val references = Regex("\\[?(M[0-9]{5})]?(?![0-9])")

@Composable
internal fun MarkdownReport(markdown: String, onReference: ((String) -> Unit)? = null) {
    val document = remember(markdown) { parser.parse(markdown) }
    SelectionContainer {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            for (child in document.children()) Block(child, onReference)
        }
    }
}

private fun Node.children(): Sequence<Node> = generateSequence(firstChild) { it.next }

@Composable
private fun Block(node: Node, onReference: ((String) -> Unit)?) {
    when (node) {
        is Heading -> Text(
            inlineText(node, onReference),
            style = if (node.level <= 2) MaterialTheme.typography.titleLarge else MaterialTheme.typography.titleMedium,
        )
        is Paragraph -> Text(inlineText(node, onReference))
        is FencedCodeBlock -> CodeBlock(node.literal)
        is IndentedCodeBlock -> CodeBlock(node.literal)
        is ThematicBreak -> HorizontalDivider()
        is BlockQuote -> Surface(color = MaterialTheme.colorScheme.surfaceContainerLow) {
            Column(Modifier.fillMaxWidth().padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                for (child in node.children()) Block(child, onReference)
            }
        }
        is HtmlBlock -> Text(node.literal.trim())
        is OrderedList, is BulletList -> {
            val start = (node as? OrderedList)?.markerStartNumber ?: 1
            Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
                for ((index, item) in node.children().withIndex()) {
                    Row(horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                        Text(if (node is OrderedList) "${start + index}." else "•")
                        Column(Modifier.weight(1f)) { for (child in item.children()) Block(child, onReference) }
                    }
                }
            }
        }
        is TableBlock -> Column(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(1.dp),
        ) {
            for (section in node.children()) {
                for (tableRow in section.children()) {
                    Row(horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                        for (cell in tableRow.children().filterIsInstance<TableCell>()) {
                            Surface(
                                color = if (cell.isHeader) MaterialTheme.colorScheme.surfaceContainerHigh else MaterialTheme.colorScheme.surfaceContainerLow,
                            ) {
                                Text(
                                    inlineText(cell, onReference), Modifier.width(148.dp).padding(8.dp),
                                    style = if (cell.isHeader) MaterialTheme.typography.titleSmall else MaterialTheme.typography.bodySmall,
                                )
                            }
                        }
                    }
                }
            }
        }
        else -> for (child in node.children()) Block(child, onReference)
    }
}

@Composable
private fun CodeBlock(code: String) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainer, modifier = Modifier.fillMaxWidth()) {
        Text(
            code.trimEnd(), Modifier.horizontalScroll(rememberScrollState()).padding(12.dp),
            fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall,
        )
    }
}

@Composable
private fun inlineText(node: Node, onReference: ((String) -> Unit)?): AnnotatedString {
    val links = TextLinkStyles(SpanStyle(color = MaterialTheme.colorScheme.primary, textDecoration = TextDecoration.Underline))
    return buildAnnotatedString {
        for (child in node.children()) appendInline(child, links, onReference, true)
    }
}

private fun AnnotatedString.Builder.appendInline(node: Node, links: TextLinkStyles, onReference: ((String) -> Unit)?, scan: Boolean) {
    fun descendants(scanReferences: Boolean = scan) {
        for (child in node.children()) appendInline(child, links, onReference, scanReferences)
    }

    when (node) {
        is org.commonmark.node.Text -> {
            val text = node.literal
            if (!scan || onReference == null) { append(text); return }
            var offset = 0
            for (match in references.findAll(text)) {
                append(text.substring(offset, match.range.first))
                val id = match.groupValues[1]
                withLink(LinkAnnotation.Clickable(id, links) { onReference(id) }) { append(match.value) }
                offset = match.range.last + 1
            }
            append(text.substring(offset))
        }
        is StrongEmphasis -> withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { descendants() }
        is Emphasis -> withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { descendants() }
        is Code -> withStyle(SpanStyle(fontFamily = FontFamily.Monospace)) { append(node.literal) }
        is SoftLineBreak, is HardLineBreak -> append('\n')
        is Link -> {
            val url = runCatching { URI(node.destination) }.getOrNull()
            if (url?.scheme?.lowercase() in setOf("https", "http") && url?.host != null) {
                withLink(LinkAnnotation.Url(node.destination, links)) { descendants(false) }
            } else descendants()
        }
        is org.commonmark.node.Image -> { append("［图片］"); descendants(false) }
        is HtmlInline -> append(node.literal)
        else -> descendants()
    }
}
