package io.github.jamezuk.lyrionanywhere.ui.library

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.jamezuk.lyrionanywhere.core.Placement
import io.github.jamezuk.lyrionanywhere.core.Recording
import io.github.jamezuk.lyrionanywhere.core.TrackGroup
import io.github.jamezuk.lyrionanywhere.core.Work
import io.github.jamezuk.lyrionanywhere.data.heading
import io.github.jamezuk.lyrionanywhere.data.subheading
import io.github.jamezuk.lyrionanywhere.ui.R
import io.github.jamezuk.lyrionanywhere.ui.components.ArtworkImage
import io.github.jamezuk.lyrionanywhere.ui.components.EmptyState
import io.github.jamezuk.lyrionanywhere.ui.components.ErrorState
import io.github.jamezuk.lyrionanywhere.ui.components.LoadingState
import io.github.jamezuk.lyrionanywhere.ui.components.PlacementMenu
import io.github.jamezuk.lyrionanywhere.ui.components.placementActions

// Classical works (issue #56): the works list, a work's page, a composer's Works section and
// an album's group headings.

/** "N recordings" for a work held by [albums] albums; null for one (or none). */
@Composable
internal fun recordingsLine(albums: Int): String? =
    if (albums > 1) LocalResources.current.getQuantityString(R.plurals.recording_count, albums, albums) else null

/** Play (a button) and ⋮ with Play next and Add to queue, for [name]. */
@Composable
private fun PlayAndMenu(name: String, onPlay: (Placement) -> Unit, tag: String) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        IconButton(onClick = { onPlay(Placement.PLAY_NOW) }, modifier = Modifier.testTag("$tag-play")) {
            Icon(Icons.Outlined.PlayArrow, contentDescription = stringResource(R.string.play_named, name))
        }
        PlacementMenu(name, onPlayNext = { onPlay(Placement.PLAY_NEXT) }, onAdd = { onPlay(Placement.ADD_TO_QUEUE) })
    }
}

/** A work in a list: its title, and how many recordings when more than one. */
@Composable
private fun WorkRow(work: Work, onWork: (Work) -> Unit, modifier: Modifier = Modifier) {
    val title = work.title.ifBlank { stringResource(R.string.unknown_work) }
    ListItem(
        leadingContent = { ArtworkImage(work.artwork, 120, contentDescription = null, modifier = Modifier.size(40.dp), corner = 4.dp) },
        headlineContent = { Text(title, maxLines = 2, overflow = TextOverflow.Ellipsis) },
        supportingContent = recordingsLine(work.albumCount.toInt())?.let { { Text(it, maxLines = 1) } },
        modifier = modifier.clickable(onClickLabel = stringResource(R.string.open_work)) { onWork(work) },
    )
}

/** All works, by composer (LMS's order), with a search box; paged as it scrolls. */
@Composable
fun WorksScreen(
    state: PagedState<Work>,
    query: String,
    onQuery: (String) -> Unit,
    onWork: (Work) -> Unit,
    onLoadMore: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val focusManager = LocalFocusManager.current
    Column(modifier.testTag("works")) {
        OutlinedTextField(
            value = query,
            onValueChange = onQuery,
            label = { Text(stringResource(R.string.works_search)) },
            singleLine = true,
            leadingIcon = { Icon(Icons.Outlined.Search, contentDescription = null) },
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            // The list follows the text as it is typed: Search just closes the keyboard.
            keyboardActions = KeyboardActions(onSearch = { focusManager.clearFocus() }),
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
        )
        val empty = stringResource(if (query.isBlank()) R.string.no_works else R.string.no_works_match)
        when {
            state.failedEmpty -> ErrorState(state.error!!, onLoadMore)
            state.items.isEmpty() && state.loading -> LoadingState()
            state.items.isEmpty() && state.endReached -> EmptyState(empty)
            else -> {
                val rows = remember(state.items) { worksRows(state.items) }
                val list = rememberLazyListState()
                LoadMoreWhenNear(
                    lastVisible = { list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 },
                    total = { rows.size },
                    onLoadMore = onLoadMore,
                )
                val unknown = stringResource(R.string.unknown_composer)
                LazyColumn(state = list, modifier = Modifier.fillMaxSize()) {
                    items(rows, key = { it.key }) { row ->
                        when (row) {
                            is WorksRow.Composer -> SectionHeader(row.name.ifEmpty { unknown }, maxLines = 2)
                            is WorksRow.Item -> WorkRow(row.work, onWork)
                        }
                    }
                    if (!state.endReached || state.error != null) item { PageFooter(state, onLoadMore) }
                }
            }
        }
    }
}

/** What a work's page can do. */
data class WorkActions(
    val onRetry: () -> Unit,
    /** Open the album of a recording (at the work). */
    val onAlbum: (Recording) -> Unit,
    /** Play a recording's tracks now, next or at the end. */
    val onPlay: (Recording, Placement) -> Unit,
    /** Open the composer's page as composer (null: not a link). */
    val onComposer: ((Long, String) -> Unit)? = null,
)

/**
 * A work's page: its title, its composer (a link to their page as composer) and its
 * recordings. [title] is shown until (or if) the work itself can't be read.
 */
@Composable
fun WorkScreen(state: Loadable<WorkDetail>, actions: WorkActions, modifier: Modifier = Modifier, title: String = "") {
    when (state) {
        Loadable.Loading -> LoadingState(modifier)
        is Loadable.Failed -> ErrorState(state.error, actions.onRetry, modifier)
        is Loadable.Ready -> {
            val d = state.value
            if (d.work == null && d.recordings.isEmpty()) {
                EmptyState(stringResource(R.string.work_not_found), modifier)
                return
            }
            val name = d.work?.title?.ifBlank { null } ?: title.ifBlank { null } ?: stringResource(R.string.unknown_work)
            LazyColumn(modifier.fillMaxSize().testTag("work-page")) {
                item(key = "header") { WorkHeader(name, d, actions.onComposer) }
                if (d.recordings.isEmpty()) {
                    item(key = "none") { Text(stringResource(R.string.no_recordings), Modifier.padding(16.dp)) }
                } else {
                    item(key = "recordings") { SectionHeader(stringResource(R.string.section_recordings)) }
                }
                itemsIndexed(d.recordings, key = { i, r -> "recording-${r.albumId}-$i" }) { i, r ->
                    RecordingRow(r, actions, Modifier.testTag("recording-$i"))
                }
            }
        }
    }
}

@Composable
private fun WorkHeader(name: String, d: WorkDetail, onComposer: ((Long, String) -> Unit)?) {
    val scheme = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().padding(16.dp)) {
        Text(stringResource(R.string.kind_work).uppercase(), style = MaterialTheme.typography.labelMedium, color = scheme.onSurfaceVariant)
        Text(name, style = MaterialTheme.typography.headlineSmall, modifier = Modifier.semantics { heading() }.testTag("work-title"))
        val composer = d.work?.composer?.takeIf { it.isNotBlank() }
        val composerId = d.work?.composerId
        if (composer != null) {
            val link = onComposer?.takeIf { composerId != null }
            Text(
                composer,
                style = MaterialTheme.typography.titleMedium,
                color = if (link != null) scheme.primary else scheme.onSurfaceVariant,
                // A link: underlined, so it doesn't rely on colour alone.
                textDecoration = if (link != null) TextDecoration.Underline else null,
                modifier = Modifier.testTag("work-composer").then(
                    if (link != null) {
                        Modifier.heightIn(min = 48.dp)
                            .clickable(onClickLabel = stringResource(R.string.open_composer)) { link(composerId!!, composer) }
                            .padding(vertical = 12.dp)
                    } else {
                        Modifier
                    },
                ),
            )
        }
        if (d.recordings.isNotEmpty()) {
            Text(
                LocalResources.current.getQuantityString(R.plurals.recording_count, d.recordings.size, d.recordings.size),
                style = MaterialTheme.typography.bodyMedium,
                color = scheme.onSurfaceVariant,
            )
        }
    }
}

/**
 * A recording: cover, performers (or, with none named, the album's title alone), album and
 * year, and its performance label as the tag gives it. Tap to open the album; Play, Play
 * next and Add to queue play exactly its tracks.
 */
@Composable
private fun RecordingRow(r: Recording, actions: WorkActions, modifier: Modifier = Modifier) {
    val album = r.album.ifBlank { stringResource(R.string.unknown_album) }
    val performers = r.performers.map { it.name.trim() }.filter { it.isNotEmpty() }.joinToString(", ")
    val headline = performers.ifEmpty { album }
    val line = listOfNotNull(album.takeIf { performers.isNotEmpty() }, r.year?.toString()).joinToString(" · ")
    val performance = r.performance?.trim()?.takeIf { it.isNotEmpty() }
    // What its buttons are called: two performances on one album are told apart.
    val name = listOfNotNull(headline, performance).joinToString(", ")
    val play = { p: Placement -> actions.onPlay(r, p) }
    ListItem(
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        leadingContent = { ArtworkImage(r.artwork, 120, contentDescription = null, modifier = Modifier.size(56.dp), corner = 4.dp) },
        headlineContent = { Text(headline, maxLines = 2, overflow = TextOverflow.Ellipsis) },
        supportingContent = if (line.isNotEmpty() || performance != null) {
            {
                Column {
                    if (line.isNotEmpty()) Text(line, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    performance?.let { Text(it, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.testTag("recording-performance")) }
                }
            }
        } else {
            null
        },
        trailingContent = { PlayAndMenu(name, play, "recording") },
        modifier = modifier
            .clickable(onClickLabel = stringResource(R.string.open_album)) { actions.onAlbum(r) }
            .placementActions(name, { play(Placement.PLAY_NEXT) }, { play(Placement.ADD_TO_QUEUE) }),
    )
}

/** How many of a composer's works show before "Show all works". */
internal const val WORKS_SHOWN = 8

/**
 * A composer's *Works* section (their artist page): their works, the first few and then all
 * on request. Nothing when they have none.
 */
@Composable
fun WorksSection(works: List<Work>, onWork: (Work) -> Unit, modifier: Modifier = Modifier) {
    if (works.isEmpty()) return
    var all by rememberSaveable { mutableStateOf(false) }
    Column(modifier.fillMaxWidth().testTag("works-section")) {
        SectionHeader(stringResource(R.string.section_works))
        val shown = if (all) works else works.take(WORKS_SHOWN)
        shown.forEach { w -> WorkRow(w, onWork) }
        if (works.size > WORKS_SHOWN) {
            TextButton(onClick = { all = !all }, modifier = Modifier.padding(horizontal = 8.dp).testTag("works-show-all")) {
                Text(if (all) stringResource(R.string.works_show_fewer) else stringResource(R.string.works_show_all, works.size))
            }
        }
    }
}

/**
 * An album's group heading: the work (or the grouping), the grouping beneath a work, the
 * composer and the performance label; the title opens the work's page ([onWork], when works
 * can be browsed); Play, Play next and Add to queue act on exactly the group's tracks.
 */
@Composable
internal fun GroupHeading(
    group: TrackGroup,
    continued: Boolean,
    onWork: (() -> Unit)?,
    onPlay: ((Placement) -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val title = group.heading ?: return
    val shown = if (continued) stringResource(R.string.work_continued, title) else title
    val scheme = MaterialTheme.colorScheme
    Row(
        modifier.fillMaxWidth().padding(start = 16.dp, top = 12.dp, end = 4.dp).testTag("work-group"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).padding(end = 4.dp)) {
            Text(
                shown,
                style = MaterialTheme.typography.titleMedium,
                color = scheme.primary,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
                // A link: underlined, so it doesn't rely on colour alone.
                textDecoration = if (onWork != null) TextDecoration.Underline else null,
                modifier = Modifier
                    .semantics { heading() }
                    .testTag("work-group-title")
                    .then(
                        if (onWork != null) {
                            Modifier.heightIn(min = 48.dp).clickable(onClickLabel = stringResource(R.string.open_work), onClick = onWork).padding(vertical = 12.dp)
                        } else {
                            Modifier
                        },
                    ),
            )
            group.subheading?.let { Text(it, style = MaterialTheme.typography.bodyMedium, maxLines = 2, overflow = TextOverflow.Ellipsis) }
            val details = listOfNotNull(
                group.composer?.trim()?.takeIf { it.isNotEmpty() },
                group.performance?.trim()?.takeIf { it.isNotEmpty() },
            ).joinToString(" · ")
            if (details.isNotEmpty()) {
                Text(details, style = MaterialTheme.typography.bodySmall, color = scheme.onSurfaceVariant, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        }
        // Its buttons' name: two performances of one work on the album are told apart.
        if (onPlay != null) PlayAndMenu(listOfNotNull(title, group.performance?.trim()?.takeIf { it.isNotEmpty() }).joinToString(", "), onPlay, "work-group")
    }
}

/** The line between a headed group and the plain tracks after it. */
@Composable
internal fun GroupBreak() {
    HorizontalDivider(Modifier.padding(horizontal = 16.dp, vertical = 8.dp).testTag("work-group-break"))
}
