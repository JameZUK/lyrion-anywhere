package io.github.jamezuk.lyrionanywhere.ui.library

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.PlaylistAdd
import androidx.compose.material.icons.automirrored.outlined.PlaylistPlay
import androidx.compose.material.icons.automirrored.outlined.Sort
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.DownloadDone
import androidx.compose.material.icons.outlined.GraphicEq
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.Shuffle
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.jamezuk.lyrionanywhere.core.Album
import io.github.jamezuk.lyrionanywhere.core.AlbumSort
import io.github.jamezuk.lyrionanywhere.core.Artist
import io.github.jamezuk.lyrionanywhere.core.Placement
import io.github.jamezuk.lyrionanywhere.core.Track
import io.github.jamezuk.lyrionanywhere.core.TrackGroup
import io.github.jamezuk.lyrionanywhere.ui.R
import io.github.jamezuk.lyrionanywhere.ui.components.OverflowRow
import io.github.jamezuk.lyrionanywhere.ui.components.RowAction
import io.github.jamezuk.lyrionanywhere.ui.components.ArtworkImage
import io.github.jamezuk.lyrionanywhere.ui.components.EmptyState
import io.github.jamezuk.lyrionanywhere.ui.components.ErrorState
import io.github.jamezuk.lyrionanywhere.ui.components.LoadingState
import io.github.jamezuk.lyrionanywhere.ui.components.errorMessage
import io.github.jamezuk.lyrionanywhere.ui.components.formatDuration
import io.github.jamezuk.lyrionanywhere.ui.menus.More
import io.github.jamezuk.lyrionanywhere.ui.menus.MoreRequest
import io.github.jamezuk.lyrionanywhere.ui.theme.ArtTinted

private const val GRID_ART_PX = 300
private const val LIST_ART_PX = 120

/** Load the next page when the list nears its end. */
@Composable
internal fun LoadMoreWhenNear(lastVisible: () -> Int, total: () -> Int, onLoadMore: () -> Unit) {
    val near by remember { derivedStateOf { total() > 0 && lastVisible() >= total() - 20 } }
    LaunchedEffect(near) { if (near) onLoadMore() }
}

@Composable
internal fun PageFooter(state: PagedState<*>, onRetry: () -> Unit) {
    Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) {
        when {
            state.loading -> CircularProgressIndicator(Modifier.size(24.dp))
            state.error != null -> Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Text(
                    errorMessage(state.error),
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                )
                TextButton(onClick = onRetry) { Text(stringResource(R.string.action_retry)) }
            }
        }
    }
}

@Composable
fun sortLabel(sort: AlbumSort): String = stringResource(
    when (sort) {
        AlbumSort.TITLE -> R.string.sort_title
        AlbumSort.ARTIST -> R.string.sort_artist
        AlbumSort.YEAR -> R.string.sort_year
        AlbumSort.NEWEST -> R.string.sort_newest
        AlbumSort.RANDOM -> R.string.sort_random
    },
)

/** The keys that open a context menu: Menu, or Shift+F10. */
internal fun isContextMenuKey(e: KeyEvent): Boolean =
    e.key == Key.Menu || (e.key == Key.F10 && e.isShiftPressed)

/** Album orders offered on album lists (random has its own page). */
val ALBUM_SORTS = listOf(AlbumSort.TITLE, AlbumSort.ARTIST, AlbumSort.YEAR, AlbumSort.NEWEST)

@Composable
fun AlbumSortMenu(sort: AlbumSort, onSort: (AlbumSort) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { open = true }) {
            Icon(Icons.AutoMirrored.Outlined.Sort, contentDescription = stringResource(R.string.sort_albums))
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            ALBUM_SORTS.forEach { s ->
                DropdownMenuItem(
                    text = { Text(sortLabel(s)) },
                    onClick = {
                        open = false
                        onSort(s)
                    },
                    trailingIcon = if (s == sort) {
                        { Icon(Icons.Outlined.Check, contentDescription = null) }
                    } else {
                        null
                    },
                    modifier = Modifier.semantics { selected = s == sort },
                )
            }
        }
    }
}

/** A grid of albums, paged as it scrolls, with loading, empty and error states. */
@Composable
fun AlbumGrid(
    state: PagedState<Album>,
    onAlbum: (Album) -> Unit,
    onLoadMore: () -> Unit,
    modifier: Modifier = Modifier,
    onMore: ((MoreRequest) -> Unit)? = null,
    empty: String? = null,
    header: (@Composable () -> Unit)? = null,
) {
    when {
        state.failedEmpty && header == null -> ErrorState(state.error!!, onRetry = onLoadMore, modifier = modifier)
        state.items.isEmpty() && state.loading && header == null -> LoadingState(modifier)
        state.items.isEmpty() && state.endReached && header == null ->
            EmptyState(empty ?: stringResource(R.string.no_albums), modifier)
        else -> {
            val grid = rememberLazyGridState()
            LoadMoreWhenNear(
                lastVisible = { grid.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 },
                total = { state.items.size },
                onLoadMore = onLoadMore,
            )
            LazyVerticalGrid(
                columns = GridCells.Adaptive(150.dp),
                state = grid,
                contentPadding = PaddingValues(12.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
                modifier = modifier.fillMaxSize(),
            ) {
                if (header != null) item(span = { GridItemSpan(maxLineSpan) }) { header() }
                albumItems(state.items, onAlbum, onMore)
                if (header != null && state.items.isEmpty() && state.endReached) {
                    item(span = { GridItemSpan(maxLineSpan) }) { Text(empty ?: stringResource(R.string.no_albums)) }
                }
                if (!state.endReached || state.error != null) {
                    item(span = { GridItemSpan(maxLineSpan) }) { PageFooter(state, onLoadMore) }
                }
            }
        }
    }
}

internal fun LazyGridScope.albumItems(albums: List<Album>, onAlbum: (Album) -> Unit, onMore: ((MoreRequest) -> Unit)?, prefix: String = "") {
    itemsIndexed(albums, key = { i, a -> "$prefix${a.id}-$i" }) { _, album ->
        AlbumTile(album, onClick = { onAlbum(album) }, onMore = onMore?.let { m -> { m(More.album(album)) } })
    }
}

/**
 * An album: tap to open; long-press for "More…" (TalkBack offers it as the long-press
 * action; on a keyboard, the Menu key or Shift+F10).
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun AlbumTile(album: Album, onClick: () -> Unit, onMore: (() -> Unit)? = null, showArtist: Boolean = true) {
    val moreLabel = stringResource(R.string.action_more)
    Column(
        Modifier
            .onPreviewKeyEvent { e ->
                if (onMore != null && e.type == KeyEventType.KeyDown && isContextMenuKey(e)) {
                    onMore()
                    true
                } else {
                    false
                }
            }
            .combinedClickable(
                onClickLabel = stringResource(R.string.open_album),
                onLongClickLabel = if (onMore != null) moreLabel else null,
                onLongClick = onMore,
                onClick = onClick,
            )
            .padding(bottom = 4.dp),
    ) {
        ArtworkImage(album.artwork, GRID_ART_PX, contentDescription = null, modifier = Modifier.fillMaxWidth())
        Text(
            album.title.ifEmpty { stringResource(R.string.unknown_album) },
            style = MaterialTheme.typography.titleSmall,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(top = 6.dp),
        )
        val sub = if (showArtist) album.artist else album.year?.toString()
        sub?.let {
            Text(
                it,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
fun ArtistList(
    state: PagedState<Artist>,
    onArtist: (Artist) -> Unit,
    onLoadMore: () -> Unit,
    modifier: Modifier = Modifier,
    onMore: ((MoreRequest) -> Unit)? = null,
    header: (@Composable () -> Unit)? = null,
) {
    when {
        state.failedEmpty && header == null -> ErrorState(state.error!!, onRetry = onLoadMore, modifier = modifier)
        state.items.isEmpty() && state.loading && header == null -> LoadingState(modifier)
        state.items.isEmpty() && state.endReached && header == null -> EmptyState(stringResource(R.string.no_artists), modifier)
        else -> {
            val list = rememberLazyListState()
            LoadMoreWhenNear(
                lastVisible = { list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 },
                total = { state.items.size },
                onLoadMore = onLoadMore,
            )
            LazyColumn(state = list, modifier = modifier.fillMaxSize()) {
                if (header != null) item { header() }
                itemsIndexed(state.items, key = { i, a -> "${a.id}-$i" }) { _, artist ->
                    val name = artist.name.ifEmpty { stringResource(R.string.unknown_artist) }
                    ListItem(
                        headlineContent = { Text(name) },
                        trailingContent = onMore?.let { m ->
                            {
                                IconButton(onClick = { m(More.artist(artist)) }) {
                                    Icon(Icons.Outlined.MoreVert, stringResource(R.string.more_for, name))
                                }
                            }
                        },
                        modifier = Modifier.clickable(onClickLabel = stringResource(R.string.open_artist)) { onArtist(artist) },
                    )
                }
                if (header != null && state.items.isEmpty() && state.endReached) {
                    item { Text(stringResource(R.string.no_artists), Modifier.padding(16.dp)) }
                }
                if (!state.endReached || state.error != null) {
                    item { PageFooter(state, onLoadMore) }
                }
            }
        }
    }
}

/**
 * A page header's buttons (album, artist, playlist, genre): Play, Shuffle, Download (where
 * downloads are offered here) and ⋮. One row that never wraps. ⋮ opens the item's sheet
 * ([onMore]), which has Play next, Add to queue and Download too; without one, ⋮ is a small
 * menu of Play next and Add to queue. On a row too narrow for Download, it is left to ⋮.
 */
@Composable
fun PlayButtons(
    onPlay: (Placement) -> Unit,
    onShuffle: (() -> Unit)?,
    onMore: (() -> Unit)?,
    modifier: Modifier = Modifier,
    playLabel: Int = R.string.action_play,
    /** "Download" (offline), when downloads are offered here. */
    onDownload: (() -> Unit)? = null,
    downloadMark: io.github.jamezuk.lyrionanywhere.ui.offline.DownloadMark = io.github.jamezuk.lyrionanywhere.ui.offline.DownloadMark.NONE,
) {
    val actions = buildList {
        if (onDownload != null) {
            val all = downloadMark == io.github.jamezuk.lyrionanywhere.ui.offline.DownloadMark.ALL
            val label = stringResource(
                when (downloadMark) {
                    io.github.jamezuk.lyrionanywhere.ui.offline.DownloadMark.ALL -> R.string.downloaded
                    io.github.jamezuk.lyrionanywhere.ui.offline.DownloadMark.SOME -> R.string.download_rest
                    io.github.jamezuk.lyrionanywhere.ui.offline.DownloadMark.NONE -> R.string.action_download
                },
            )
            add(
                RowAction(label, if (all) Icons.Outlined.DownloadDone else Icons.Outlined.Download, onDownload, tag = "play-buttons-download") {
                    io.github.jamezuk.lyrionanywhere.ui.offline.DownloadButton(downloadMark, onDownload, Modifier.testTag("play-buttons-download"))
                },
            )
        }
    }
    val nextLabel = stringResource(R.string.action_play_next)
    val addLabel = stringResource(R.string.action_add_to_queue)
    // Without a sheet of its own, ⋮ still offers where else it can go in the queue.
    val menuItems = if (onMore == null) {
        listOf(
            RowAction(nextLabel, Icons.AutoMirrored.Outlined.PlaylistPlay, { onPlay(Placement.PLAY_NEXT) }, tag = "play-buttons-next") {},
            RowAction(addLabel, Icons.AutoMirrored.Outlined.PlaylistAdd, { onPlay(Placement.ADD_TO_QUEUE) }, tag = "play-buttons-add") {},
        )
    } else {
        emptyList()
    }
    OverflowRow(
        actions = actions,
        menuLabel = stringResource(R.string.action_more),
        menuTag = "play-buttons-more",
        modifier = modifier,
        spacing = 8.dp,
        pinned = {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = { onPlay(Placement.PLAY_NOW) }, modifier = Modifier.testTag("play-buttons-play")) {
                    Icon(Icons.Outlined.PlayArrow, contentDescription = null)
                    Text(stringResource(playLabel), Modifier.padding(start = 4.dp), maxLines = 1)
                }
                if (onShuffle != null) {
                    FilledTonalButton(onClick = onShuffle, modifier = Modifier.testTag("play-buttons-shuffle")) {
                        Icon(Icons.Outlined.Shuffle, contentDescription = null)
                        Text(stringResource(R.string.shuffle), Modifier.padding(start = 4.dp), maxLines = 1)
                    }
                }
            }
        },
        onMore = onMore,
        moreLabel = stringResource(R.string.action_more_item),
        menuItems = menuItems,
        dropMoved = true,
    )
}

/** A page header tinted by the artwork's colours: art, kind, title, lines, buttons. */
@Composable
fun TintedHeader(
    artwork: String?,
    kind: String,
    title: String,
    lines: List<String>,
    buttons: @Composable () -> Unit,
    onLine: ((Int) -> Unit)? = null,
    /** In place of the artwork (an artist's photo). */
    art: (@Composable () -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    Column(
        Modifier
            .fillMaxWidth()
            .background(Brush.verticalGradient(listOf(scheme.primaryContainer, scheme.background)))
            .padding(16.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (art != null) {
            art()
        } else {
            // Decorative: the title beside it is the heading.
            ArtworkImage(
                artwork,
                600,
                contentDescription = null,
                modifier = Modifier.widthIn(max = 320.dp).fillMaxWidth(0.72f),
                corner = 12.dp,
            )
        }
        Text(
            kind.uppercase(),
            style = MaterialTheme.typography.labelMedium,
            color = scheme.onPrimaryContainer,
            modifier = Modifier.padding(top = 8.dp),
        )
        Text(
            title,
            style = MaterialTheme.typography.headlineSmall,
            color = scheme.onBackground,
            modifier = Modifier.semantics { heading() },
        )
        lines.forEachIndexed { i, line ->
            val click = onLine?.takeIf { i == 0 }
            Text(
                line,
                style = if (i == 0) MaterialTheme.typography.titleMedium else MaterialTheme.typography.bodyMedium,
                color = if (i == 0) scheme.primary else scheme.onSurfaceVariant,
                // A link: underlined, so it doesn't rely on colour alone.
                textDecoration = if (click != null) TextDecoration.Underline else null,
                modifier = if (click != null) {
                    Modifier.clickable(onClickLabel = stringResource(R.string.open_artist)) { click(i) }.padding(vertical = 12.dp)
                } else {
                    Modifier
                },
            )
        }
        buttons()
    }
}

/** What the album page can do. */
data class AlbumActions(
    val onRetry: () -> Unit,
    val onPlay: (Placement, Int?) -> Unit,
    val onShuffle: () -> Unit,
    val onPlayTrack: (Track) -> Unit,
    val onArtist: (Long, String) -> Unit,
    val onMore: (MoreRequest) -> Unit,
    /** Download the album (offline); null where downloads aren't offered. */
    val onDownload: (() -> Unit)? = null,
    /** Which of the album's tracks are on the device. */
    val downloaded: Set<Long> = emptySet(),
    /** "Start radio" and "More like this" (A6), when the server offers them. */
    val discovery: io.github.jamezuk.lyrionanywhere.ui.discovery.DiscoveryUiState =
        io.github.jamezuk.lyrionanywhere.ui.discovery.DiscoveryUiState(),
    val onStartRadio: () -> Unit = {},
    val onSimilar: (io.github.jamezuk.lyrionanywhere.core.MenuItem) -> Unit = {},
    /** Play a track next or add it to the queue (its row's swipes); null: no swipes. */
    val onQueueTrack: ((Track, Placement) -> Unit)? = null,
    /** Play exactly a group's tracks (a work or grouping, issue #56); null: no group buttons. */
    val onPlayGroup: ((TrackGroup, Placement) -> Unit)? = null,
    /** Open a work's page (id, title); null while works can't be browsed (headings aren't links). */
    val onWork: ((Long, String) -> Unit)? = null,
)

/** The album page: large art, details, Play/Shuffle/Add/More, and tracks by disc. */
@Composable
fun AlbumScreen(
    state: Loadable<AlbumDetail>,
    actions: AlbumActions,
    modifier: Modifier = Modifier,
    /** The album's review (X5), when there is one. */
    review: String? = null,
    /** Open at this work's group (a recording opened from the work's page), and its performance. */
    focusWork: Long? = null,
    focusPerformance: String? = null,
) {
    when (state) {
        Loadable.Loading -> LoadingState(modifier)
        is Loadable.Failed -> ErrorState(state.error, actions.onRetry, modifier)
        is Loadable.Ready -> {
            val d = state.value
            val album = d.album
            val rows = remember(d) { d.rows }
            val list = rememberLazyListState()
            // Once: a recording opened from its work's page starts at that work's group.
            var focused by rememberSaveable { mutableStateOf(false) }
            LaunchedEffect(d, focusWork) {
                if (focused || focusWork == null) return@LaunchedEffect
                focused = true
                // The header is the list's first item; the rows follow it.
                d.rowOfWork(focusWork, focusPerformance)?.let { list.scrollToItem(1 + it) }
            }
            ArtTinted(album?.artwork) {
                LazyColumn(
                    modifier.fillMaxSize().background(MaterialTheme.colorScheme.background),
                    state = list,
                    contentPadding = PaddingValues(bottom = 16.dp),
                ) {
                    item {
                        val details = listOfNotNull(
                            d.year?.toString(),
                            d.genres.take(2).joinToString(", ").ifEmpty { null },
                            pluralTracks(d.tracks.size),
                            formatDuration(d.totalSecs).takeIf { d.totalSecs > 0 },
                        ).joinToString(" · ")
                        val title = album?.title?.ifEmpty { null } ?: stringResource(R.string.unknown_album)
                        TintedHeader(
                            artwork = album?.artwork,
                            kind = stringResource(R.string.title_album),
                            title = title,
                            lines = listOfNotNull(album?.artist, details, d.formats.joinToString(", ").ifEmpty { null }),
                            onLine = if (album?.artist != null && album.artistId != null) {
                                { actions.onArtist(album.artistId!!, album.artist!!) }
                            } else {
                                null
                            },
                            buttons = {
                                PlayButtons(
                                    onPlay = { actions.onPlay(it, null) },
                                    onShuffle = actions.onShuffle,
                                    onMore = album?.let { a -> { actions.onMore(More.album(a)) } },
                                    modifier = Modifier.padding(top = 8.dp),
                                    onDownload = actions.onDownload,
                                    downloadMark = io.github.jamezuk.lyrionanywhere.ui.offline.downloadMark(
                                        d.tracks.mapNotNull { it.id },
                                        actions.downloaded,
                                    ),
                                )
                            },
                        )
                        if (review != null) {
                            ExpandableInfo(stringResource(R.string.info_review), review, Modifier.padding(horizontal = 16.dp))
                        }
                        HorizontalDivider()
                    }
                    if (d.tracks.isEmpty()) {
                        item { EmptyState(stringResource(R.string.no_tracks), Modifier.padding(24.dp)) }
                    }
                    // Discs and tracks; with works or groupings (issue #56), their headings too.
                    items(rows, key = { it.key }) { row ->
                        when (row) {
                            is AlbumRow.DiscHeading -> SectionHeader(stringResource(R.string.disc_number, row.number))
                            is AlbumRow.GroupHeading -> {
                                val g = row.group
                                val workId = g.workId
                                val work = g.work
                                GroupHeading(
                                    g,
                                    continued = row.continued,
                                    onWork = actions.onWork?.takeIf { workId != null && !work.isNullOrBlank() }?.let { open -> { open(workId!!, work!!) } },
                                    onPlay = actions.onPlayGroup?.let { play -> { p: Placement -> play(g, p) } },
                                )
                            }
                            is AlbumRow.Break -> GroupBreak()
                            is AlbumRow.TrackItem -> {
                                val track = row.track
                                val queue = actions.onQueueTrack?.takeIf { track.id != null }
                                BrowseSwipe(queue?.let { q -> { p: Placement -> q(track, p) } }) { m ->
                                    TrackRow(
                                        track,
                                        onClick = { actions.onPlayTrack(track) },
                                        showArtist = d.variousArtists,
                                        onMore = More.track(track)?.let { r -> { actions.onMore(r) } },
                                        modifier = m,
                                        downloaded = track.id != null && track.id in actions.downloaded,
                                    )
                                }
                            }
                        }
                    }
                    if (actions.discovery.similar.isNotEmpty()) {
                        item(key = "more-like-this") {
                            io.github.jamezuk.lyrionanywhere.ui.discovery.MoreLikeThisShelf(
                                actions.discovery,
                                actions.onSimilar,
                                Modifier.padding(top = 16.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun pluralTracks(n: Int): String =
    androidx.compose.ui.platform.LocalResources.current.getQuantityString(R.plurals.track_count, n, n)

/**
 * A track: tap to play from it. [highlighted] marks the one playing now, by colour, an
 * equaliser icon and (for TalkBack) its state, so it never relies on colour alone.
 */
@Composable
fun TrackRow(
    track: Track,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    highlighted: Boolean = false,
    showArt: Boolean = false,
    showArtist: Boolean = true,
    onMore: (() -> Unit)? = null,
    /** False: shown dimmed, and tapping it does nothing (it can't be played now). */
    enabled: Boolean = true,
    /** A small mark before the duration (e.g. where the track is on the phone). */
    badge: (@Composable () -> Unit)? = null,
    /** Downloaded: the one "available offline" mark (when no other [badge] is given). */
    downloaded: Boolean = false,
    /** Put the track's work (issue #56), when it has one, before the artist on the second line (the queue). */
    showWork: Boolean = false,
) {
    val playLabel = stringResource(R.string.play_track)
    val title = track.title.ifEmpty { stringResource(R.string.unknown_track) }
    val nowPlaying = stringResource(R.string.now_playing)
    ListItem(
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        leadingContent = when {
            showArt -> {
                { ArtworkImage(track.artwork, LIST_ART_PX, contentDescription = null, modifier = Modifier.size(48.dp)) }
            }
            track.trackNumber != null -> {
                { Text(track.trackNumber.toString(), Modifier.widthIn(min = 28.dp), style = MaterialTheme.typography.bodyMedium) }
            }
            else -> null
        },
        headlineContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (highlighted) {
                    Icon(
                        Icons.Outlined.GraphicEq,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.padding(end = 6.dp).size(18.dp),
                    )
                }
                Text(
                    title,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    color = if (highlighted) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.weight(1f, fill = false),
                )
            }
        },
        supportingContent = listOfNotNull(
            track.work?.trim()?.takeIf { showWork && it.isNotEmpty() },
            track.artist?.takeIf { showArtist },
        ).joinToString(" · ").takeIf { it.isNotEmpty() }?.let { { Text(it, maxLines = 1, overflow = TextOverflow.Ellipsis) } },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (badge != null) badge() else if (downloaded) io.github.jamezuk.lyrionanywhere.ui.components.OfflineMark(Modifier.testTag("offline-mark"))
                track.durationSecs?.let { Text(formatDuration(it)) }
                if (onMore != null) {
                    IconButton(onClick = onMore) { Icon(Icons.Outlined.MoreVert, stringResource(R.string.more_for, title)) }
                }
            }
        },
        modifier = modifier
            .alpha(if (enabled) 1f else DISABLED_ALPHA)
            .semantics { if (highlighted) stateDescription = nowPlaying }
            .clickable(enabled = enabled, onClickLabel = playLabel, onClick = onClick),
    )
}

/** How faint something that can't be used now is drawn (Material's disabled content). */
const val DISABLED_ALPHA = 0.38f

/** What the artist page can do. */
data class ArtistActions(
    val onRetry: () -> Unit,
    val onAlbum: (Album) -> Unit,
    val onPlay: (Placement) -> Unit,
    val onShuffle: () -> Unit,
    val onMore: (MoreRequest) -> Unit,
    /** Their albums in a role ("Appears as", Wave 2 §3.1). */
    val onRole: (io.github.jamezuk.lyrionanywhere.core.ArtistRole) -> Unit = {},
)

@Composable
fun sectionLabel(s: ArtistSection): String = stringResource(
    when (s) {
        ArtistSection.ALBUMS -> R.string.section_albums
        ArtistSection.APPEARS_ON -> R.string.section_appears_on
        ArtistSection.COMPILATIONS -> R.string.section_compilations
    },
)

/** The artist page: header art, Play all/Shuffle/More, and albums grouped by role. */
@Composable
fun ArtistScreen(
    id: Long,
    name: String,
    state: Loadable<ArtistDetail>,
    actions: ArtistActions,
    modifier: Modifier = Modifier,
    /** The artist's biography and photo (X5), once loaded. */
    info: io.github.jamezuk.lyrionanywhere.core.ArtistInfo? = null,
    /** Their works as composer (issue #56): a *Works* section when there are any. */
    works: List<io.github.jamezuk.lyrionanywhere.core.Work> = emptyList(),
    onWork: (io.github.jamezuk.lyrionanywhere.core.Work) -> Unit = {},
) {
    when (state) {
        Loadable.Loading -> LoadingState(modifier)
        is Loadable.Failed -> ErrorState(state.error, actions.onRetry, modifier)
        is Loadable.Ready -> {
            val d = state.value
            ArtTinted(d.headerArt) {
                LazyVerticalGrid(
                    columns = GridCells.Adaptive(150.dp),
                    contentPadding = PaddingValues(bottom = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp),
                    modifier = modifier.fillMaxSize().background(MaterialTheme.colorScheme.background),
                ) {
                    item(span = { GridItemSpan(maxLineSpan) }) { Column {
                        TintedHeader(
                            artwork = d.headerArt,
                            kind = stringResource(R.string.kind_artist),
                            title = name,
                            lines = listOf(
                                androidx.compose.ui.platform.LocalResources.current
                                    .getQuantityString(R.plurals.album_count, d.albums.size, d.albums.size),
                            ),
                            buttons = {
                                PlayButtons(
                                    onPlay = actions.onPlay,
                                    onShuffle = actions.onShuffle,
                                    onMore = { actions.onMore(More.artist(Artist(id, name))) },
                                    modifier = Modifier.padding(top = 8.dp),
                                )
                            },
                            art = info?.photo?.let { photo ->
                                { ArtistPhoto(photo, name, info.credits, fallback = d.headerArt) }
                            },
                        )
                        AppearsAs(d.roles, actions.onRole, Modifier.padding(top = 8.dp))
                        info?.biography?.takeIf { it.isNotBlank() }?.let { bio ->
                            ExpandableInfo(stringResource(R.string.info_biography), bio, Modifier.padding(horizontal = 16.dp))
                        }
                    }
                    }
                    if (works.isNotEmpty()) {
                        item(span = { GridItemSpan(maxLineSpan) }, key = "works") { WorksSection(works, onWork) }
                    }
                    if (d.albums.isEmpty()) {
                        item(span = { GridItemSpan(maxLineSpan) }) { EmptyState(stringResource(R.string.no_albums)) }
                    }
                    d.sections.forEach { (section, albums) ->
                        if (d.sections.size > 1) {
                            item(span = { GridItemSpan(maxLineSpan) }, key = "s-$section") { SectionHeader(sectionLabel(section)) }
                        }
                        itemsIndexed(albums, key = { i, a -> "$section-${a.id}-$i" }) { _, album ->
                            Box(Modifier.padding(horizontal = 6.dp)) {
                                AlbumTile(
                                    album,
                                    onClick = { actions.onAlbum(album) },
                                    onMore = { actions.onMore(More.album(album)) },
                                    showArtist = section != ArtistSection.ALBUMS,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun SectionHeader(text: String, modifier: Modifier = Modifier, maxLines: Int = Int.MAX_VALUE) {
    Text(
        text,
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        maxLines = maxLines,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier
            .padding(start = 16.dp, top = 16.dp, bottom = 4.dp)
            .semantics { heading() },
    )
}
