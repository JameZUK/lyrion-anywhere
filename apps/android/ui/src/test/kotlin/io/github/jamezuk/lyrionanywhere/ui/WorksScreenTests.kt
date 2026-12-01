package io.github.jamezuk.lyrionanywhere.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.ext.junit.runners.AndroidJUnit4
import io.github.jamezuk.lyrionanywhere.core.Performer
import io.github.jamezuk.lyrionanywhere.core.Placement
import io.github.jamezuk.lyrionanywhere.core.Recording
import io.github.jamezuk.lyrionanywhere.core.Track
import io.github.jamezuk.lyrionanywhere.core.TrackGroup
import io.github.jamezuk.lyrionanywhere.ui.library.AlbumActions
import io.github.jamezuk.lyrionanywhere.ui.library.AlbumDetail
import io.github.jamezuk.lyrionanywhere.ui.library.AlbumScreen
import io.github.jamezuk.lyrionanywhere.ui.library.ArtistActions
import io.github.jamezuk.lyrionanywhere.ui.library.ArtistDetail
import io.github.jamezuk.lyrionanywhere.ui.library.ArtistScreen
import io.github.jamezuk.lyrionanywhere.ui.library.LibraryDestination
import io.github.jamezuk.lyrionanywhere.ui.library.LibraryScreen
import io.github.jamezuk.lyrionanywhere.ui.library.Loadable
import io.github.jamezuk.lyrionanywhere.ui.library.PagedState
import io.github.jamezuk.lyrionanywhere.ui.library.WorkActions
import io.github.jamezuk.lyrionanywhere.ui.library.WorkDetail
import io.github.jamezuk.lyrionanywhere.ui.library.WorkScreen
import io.github.jamezuk.lyrionanywhere.ui.library.WorksScreen
import io.github.jamezuk.lyrionanywhere.ui.player.NowPlayingScreen
import io.github.jamezuk.lyrionanywhere.ui.player.QueueActions
import io.github.jamezuk.lyrionanywhere.ui.player.QueueEntry
import io.github.jamezuk.lyrionanywhere.ui.player.QueueScreen
import io.github.jamezuk.lyrionanywhere.ui.player.QueueScreenActions
import io.github.jamezuk.lyrionanywhere.ui.theme.LyrionTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

/** An album holding two works, a track on its own, a grouping, and two performances of a third work. */
internal val CLASSICAL_ALBUM = listOf(
    workTrack(1, "I. Allegro con brio", "Symphony No. 5", 2, composer = "A Composer"),
    workTrack(2, "II. Andante con moto", "Symphony No. 5", 2, composer = "A Composer"),
    workTrack(3, "Nocturne", composer = "C Composer"),
    workTrack(4, "Prelude No. 4", grouping = "Preludes, Op. 28", composer = "C Composer"),
    workTrack(5, "Prelude No. 15", grouping = "Preludes, Op. 28", composer = "C Composer"),
    workTrack(6, "Aria (1955)", "Goldberg Variations", 1, performance = "1955", composer = "B Composer"),
    workTrack(7, "Aria (1981)", "Goldberg Variations", 1, performance = "1981", composer = "B Composer"),
)

@RunWith(AndroidJUnit4::class)
@Config(sdk = [35], qualifiers = "w420dp-h2400dp")
class WorksScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private fun show(content: @Composable () -> Unit) = compose.setContent { LyrionTheme(dynamicColour = false) { content() } }

    private fun albumActions(
        played: MutableList<Pair<TrackGroup, Placement>> = mutableListOf(),
        works: MutableList<Pair<Long, String>>? = mutableListOf(),
        tracks: MutableList<Track> = mutableListOf(),
    ) = AlbumActions(
        onRetry = {},
        onPlay = { _, _ -> },
        onShuffle = {},
        onPlayTrack = { tracks += it },
        onArtist = { _, _ -> },
        onMore = {},
        onPlayGroup = { g, p -> played += g to p },
        onWork = works?.let { w -> { id, title -> w += id to title } },
    )

    private fun top(text: String) = compose.onNodeWithText(text).fetchSemanticsNode().boundsInRoot.top

    @Test
    fun anAlbumWithWorksShowsTheirHeadingsInOrderWithTheirTracksBeneath() {
        val groups = KotlinWorkRules.groups(CLASSICAL_ALBUM)
        val played = mutableListOf<Pair<TrackGroup, Placement>>()
        val works = mutableListOf<Pair<Long, String>>()
        show { AlbumScreen(Loadable.Ready(AlbumDetail(sampleAlbum(7), CLASSICAL_ALBUM, groups)), albumActions(played, works)) }
        val headings = compose.onAllNodesWithTag("work-group-title").fetchSemanticsNodes()
            .map { it.config[SemanticsProperties.Text].joinToString { t -> t.text } }
        assertEquals(listOf("Symphony No. 5", "Preludes, Op. 28", "Goldberg Variations", "Goldberg Variations"), headings)
        // Each heading, then its own tracks; a line before the track on its own.
        val order = listOf(
            "Symphony No. 5", "I. Allegro con brio", "II. Andante con moto", "Nocturne",
            "Preludes, Op. 28", "Prelude No. 4", "Prelude No. 15", "1955", "Aria (1955)", "1981", "Aria (1981)",
        )
        val tops = order.map { if (it == "Symphony No. 5" || it == "Preludes, Op. 28") top(it) else compose.onAllNodesWithText(it, substring = true).onFirst().fetchSemanticsNode().boundsInRoot.top }
        assertEquals(tops.sorted(), tops)
        compose.onNodeWithTag("work-group-break").assertExists()
        assertTrue(top("II. Andante con moto") < compose.onNodeWithTag("work-group-break").fetchSemanticsNode().boundsInRoot.top)
        assertTrue(compose.onNodeWithTag("work-group-break").fetchSemanticsNode().boundsInRoot.top < top("Nocturne"))
        // Composer and performance under the headings.
        compose.onNodeWithText("A Composer").assertIsDisplayed()
        compose.onNodeWithText("B Composer · 1955").assertIsDisplayed()
        compose.onNodeWithText("B Composer · 1981").assertIsDisplayed()
        // Play, Play next and Add to queue: exactly that group.
        compose.onNodeWithContentDescription("Play Symphony No. 5").performClick()
        compose.onNodeWithContentDescription("More options for Preludes, Op. 28").performClick()
        compose.onNodeWithText("Play next").performClick()
        // Two performances of one work: their buttons say which.
        compose.onNodeWithContentDescription("Play Goldberg Variations, 1955").assertExists()
        compose.onNodeWithContentDescription("More options for Goldberg Variations, 1981").performClick()
        compose.onNodeWithText("Add to queue").performClick()
        assertEquals(
            listOf(groups[0] to Placement.PLAY_NOW, groups[2] to Placement.PLAY_NEXT, groups[4] to Placement.ADD_TO_QUEUE),
            played,
        )
        assertEquals(listOf(listOf(1L, 2L), listOf(4L, 5L), listOf(7L)), played.map { AlbumDetail(null, CLASSICAL_ALBUM, groups).trackIds(it.first) })
        // A work's heading opens it; a grouping's is no link.
        compose.onNodeWithText("Symphony No. 5").performClick()
        assertEquals(listOf(2L to "Symphony No. 5"), works)
        compose.onNodeWithText("Preludes, Op. 28").assert(SemanticsMatcher.keyNotDefined(SemanticsActions.OnClick))
        compose.assertAccessible()
    }

    @Test
    fun withoutWorksToBrowseHeadingsAreNoLinks() {
        val groups = KotlinWorkRules.groups(CLASSICAL_ALBUM)
        show { AlbumScreen(Loadable.Ready(AlbumDetail(sampleAlbum(7), CLASSICAL_ALBUM, groups)), albumActions(works = null)) }
        compose.onNodeWithText("Symphony No. 5").assert(SemanticsMatcher.keyNotDefined(SemanticsActions.OnClick))
        // Tapping a track still plays the album from it, as on any album.
        compose.onNodeWithText("Prelude No. 4").assertIsDisplayed()
    }

    @Test
    fun anAlbumWithoutWorksIsUnchanged() {
        val tracks = listOf(sampleTrack(1, disc = 1), sampleTrack(2, disc = 2))
        val played = mutableListOf<Track>()
        show { AlbumScreen(Loadable.Ready(AlbumDetail(sampleAlbum(7), tracks, KotlinWorkRules.groups(tracks))), albumActions(tracks = played)) }
        compose.onAllNodesWithTag("work-group").assertCountEquals(0)
        compose.onAllNodesWithTag("work-group-break").assertCountEquals(0)
        compose.onNodeWithText("Disc 1").assertIsDisplayed()
        compose.onNodeWithText("Disc 2").assertIsDisplayed()
        assertTrue(top("Disc 1") < top("Track 1"))
        assertTrue(top("Track 1") < top("Disc 2"))
        assertTrue(top("Disc 2") < top("Track 2"))
        compose.onNodeWithText("Track 2").performClick()
        assertEquals(listOf(2L), played.map { it.id })
    }

    @Test
    fun anAlbumOpenedAtAWorkStartsAtItsGroup() {
        val tracks = (1..40L).map { sampleTrack(it) } + listOf(
            workTrack(41, "Aria", "Goldberg Variations", 1, performance = "1955"),
            workTrack(42, "Aria again", "Goldberg Variations", 1, performance = "1981"),
        )
        show {
            AlbumScreen(
                Loadable.Ready(AlbumDetail(sampleAlbum(7), tracks, KotlinWorkRules.groups(tracks))),
                albumActions(),
                focusWork = 1,
                focusPerformance = "1981",
            )
        }
        compose.waitForIdle()
        compose.onNodeWithText("Aria again").assertIsDisplayed()
        compose.onNodeWithText("Album 7").assertDoesNotExist()
        compose.onNodeWithText("Track 1").assertDoesNotExist()
    }

    @Test
    fun aWorksPageShowsItsComposerAndEachRecording() {
        val detail = WorkDetail(
            sampleWork(2, "Symphony No. 5", "A Composer", 7, albums = 2),
            listOf(
                Recording(3, "Symphonies Nos. 5 & 7", 1975, null, listOf(Performer("An Orchestra", 9), Performer("A Conductor", 8)), "music/3/cover"),
                Recording(1, "Two Performances", 2002, "1955", emptyList(), null),
                Recording(1, "Two Performances", null, "1981", emptyList(), null),
            ),
        )
        val albums = mutableListOf<Recording>()
        val played = mutableListOf<Pair<Recording, Placement>>()
        val composers = mutableListOf<Pair<Long, String>>()
        show {
            WorkScreen(
                Loadable.Ready(detail),
                WorkActions(onRetry = {}, onAlbum = { albums += it }, onPlay = { r, p -> played += r to p }, onComposer = { id, n -> composers += id to n }),
            )
        }
        compose.onNodeWithTag("work-title").assertIsDisplayed().assert(hasText("Symphony No. 5"))
        compose.onNodeWithText("3 recordings").assertIsDisplayed()
        compose.onNodeWithText("Recordings").assertIsDisplayed()
        compose.onNodeWithText("An Orchestra, A Conductor").assertIsDisplayed()
        compose.onNodeWithText("Symphonies Nos. 5 & 7 · 1975").assertIsDisplayed()
        // No performers named: the album's title alone (with its year, and the performance).
        compose.onAllNodesWithText("Two Performances").assertCountEquals(2)
        compose.onNodeWithText("2002").assertIsDisplayed()
        compose.onNodeWithText("1955").assertIsDisplayed()
        compose.onNodeWithText("1981").assertIsDisplayed()
        compose.onNodeWithText("A Composer").performClick()
        assertEquals(listOf(7L to "A Composer"), composers)
        compose.onNodeWithTag("recording-2").performClick()
        assertEquals(listOf(detail.recordings[2]), albums)
        compose.onNodeWithContentDescription("Play An Orchestra, A Conductor").performClick()
        compose.onNodeWithContentDescription("More options for An Orchestra, A Conductor").performClick()
        compose.onNodeWithText("Add to queue").performClick()
        assertEquals(listOf(detail.recordings[0] to Placement.PLAY_NOW, detail.recordings[0] to Placement.ADD_TO_QUEUE), played)
        compose.assertAccessible()
    }

    @Test
    fun aWorkWithoutAComposerIdOrInTheLibraryAtAll() {
        var state by androidx.compose.runtime.mutableStateOf<Loadable<WorkDetail>>(
            Loadable.Ready(WorkDetail(sampleWork(2, "Partita", "Someone", composerId = null), emptyList())),
        )
        show { WorkScreen(state, WorkActions(onRetry = {}, onAlbum = {}, onPlay = { _, _ -> }, onComposer = { _, _ -> error("not a link") })) }
        compose.onNodeWithText("Someone").assert(SemanticsMatcher.keyNotDefined(SemanticsActions.OnClick))
        compose.onNodeWithText("No recordings of this work here.").assertIsDisplayed()
        state = Loadable.Ready(WorkDetail(null, emptyList()))
        compose.onNodeWithText("This work isn’t in the library.").assertIsDisplayed()
    }

    @Test
    fun theWorksListHasComposerHeadingsAndRecordingCounts() {
        val works = listOf(
            sampleWork(1, "Symphony No. 5", "A Composer", albums = 3),
            sampleWork(2, "Symphony No. 7", "A Composer", albums = 1),
            sampleWork(3, "Goldberg Variations", "B Composer", albums = 2),
            sampleWork(4, "Anonymous piece", null),
        )
        val opened = mutableListOf<Long>()
        show { WorksScreen(PagedState(works, total = works.size), query = "", onQuery = {}, onWork = { opened += it.id }, onLoadMore = {}) }
        listOf("A Composer", "B Composer", "Unknown composer").forEach { compose.onNodeWithText(it).assertIsDisplayed() }
        assertTrue(top("A Composer") < top("Symphony No. 5"))
        assertTrue(top("Symphony No. 7") < top("B Composer"))
        compose.onNodeWithText("3 recordings").assertIsDisplayed()
        compose.onNodeWithText("2 recordings").assertIsDisplayed()
        compose.onAllNodesWithText("1 recording").assertCountEquals(0)
        compose.onNodeWithText("Goldberg Variations").performClick()
        assertEquals(listOf(3L), opened)
        compose.onNodeWithText("Search works").assertExists()
        compose.assertAccessible()
    }

    @Test
    fun theWorksListSaysWhenNothingMatches() {
        show { WorksScreen(PagedState(emptyList(), total = 0), query = "zzz", onQuery = {}, onWork = {}, onLoadMore = {}) }
        compose.onNodeWithText("No works match.").assertIsDisplayed()
    }

    @Test
    fun theLibraryOffersWorksOnlyWhenTheyCanBeBrowsed() {
        var works by androidx.compose.runtime.mutableStateOf(false)
        val opened = mutableListOf<LibraryDestination>()
        show { LibraryScreen(emptyList(), null, {}, onOpen = { opened += it }, showWorks = works) }
        compose.onNodeWithText("Works").assertDoesNotExist()
        works = true
        compose.onNode(hasText("Works") and hasClickAction()).performClick()
        assertEquals(listOf(LibraryDestination.WORKS), opened)
        assertTrue(top("Artists") < top("Works"))
        assertTrue(top("Works") < top("Playlists"))
    }

    @Test
    fun aComposersArtistPageListsTheirWorks() {
        val works = (1..12L).map { sampleWork(it, "Work $it") }
        val opened = mutableListOf<Long>()
        show {
            ArtistScreen(
                7,
                "A Composer",
                Loadable.Ready(ArtistDetail.group(listOf(sampleAlbum(1)), null)),
                ArtistActions(onRetry = {}, onAlbum = {}, onPlay = {}, onShuffle = {}, onMore = {}),
                works = works,
                onWork = { opened += it.id },
            )
        }
        compose.onNodeWithTag("works-section").performScrollTo()
        compose.onNodeWithText("Works").assertExists()
        compose.onNodeWithText("Work 8").assertExists()
        compose.onNodeWithText("Work 9").assertDoesNotExist()
        compose.onNodeWithTag("works-show-all").performScrollTo().performClick()
        compose.onNodeWithText("Work 12").performScrollTo().performClick()
        assertEquals(listOf(12L), opened)
    }

    @Test
    fun anArtistWithoutWorksHasNoWorksSection() {
        show {
            ArtistScreen(
                7,
                "A Band",
                Loadable.Ready(ArtistDetail.group(listOf(sampleAlbum(1)), null)),
                ArtistActions(onRetry = {}, onAlbum = {}, onPlay = {}, onShuffle = {}, onMore = {}),
            )
        }
        compose.onNodeWithTag("works-section").assertDoesNotExist()
    }
}

/** Now playing and the queue for a track of a work, and for any other track. */
@RunWith(AndroidJUnit4::class)
@Config(sdk = [35], qualifiers = "w420dp-h1800dp")
class WorksNowPlayingTest {
    @get:Rule
    val compose = createComposeRule()

    private fun show(content: @Composable () -> Unit) = compose.setContent { LyrionTheme(dynamicColour = false) { content() } }

    private val movement = workTrack(
        5, "I. Allegro con brio", "Symphony No. 5", 2,
        composer = "A Composer", trackArtist = "An Orchestra", band = "An Orchestra", conductor = "A Conductor", albumArtist = "A Conductor",
        // What LMS said as "artist" for this track: the composer. Not shown as a performer.
        artist = "A Composer",
    )

    private fun playing(track: Track) = auditPlayerState().let { it.copy(status = it.status!!.copy(current = track)) }

    @Test
    fun aTrackOfAWorkShowsTheWorkTheMovementTheComposerAndThePerformers() {
        val opened = mutableListOf<Pair<Long, String>>()
        show {
            NowPlayingScreen(
                playing(movement),
                clock = { 0L },
                actions = nowPlayingActions().copy(workOf = KotlinWorkRules::credits, onWork = { id, t -> opened += id to t }),
            )
        }
        compose.onNodeWithTag("now-playing-work").assertIsDisplayed().assert(hasText("Symphony No. 5"))
        compose.onNodeWithTag("now-playing-title").assert(hasText("I. Allegro con brio"))
        compose.onNodeWithText("A Composer").assertIsDisplayed()
        compose.onNodeWithTag("now-playing-performers").assert(hasText("An Orchestra, A Conductor"))
        assertTrue(top("now-playing-work") < top("now-playing-title"))
        compose.onNodeWithTag("now-playing-work").performClick()
        assertEquals(listOf(2L to "Symphony No. 5"), opened)
        compose.assertAccessible()
    }

    @Test
    fun withoutWorksToBrowseTheWorkIsNoLink() {
        show { NowPlayingScreen(playing(movement), clock = { 0L }, actions = nowPlayingActions().copy(workOf = KotlinWorkRules::credits)) }
        compose.onNodeWithTag("now-playing-work").assert(SemanticsMatcher.keyNotDefined(SemanticsActions.OnClick))
    }

    @Test
    fun anOrdinaryTrackIsShownAsBefore() {
        show { NowPlayingScreen(auditPlayerState(), clock = { 0L }, actions = nowPlayingActions().copy(workOf = KotlinWorkRules::credits, onWork = { _, _ -> })) }
        compose.onNodeWithTag("now-playing-work").assertDoesNotExist()
        compose.onNodeWithTag("now-playing-performers").assertDoesNotExist()
        compose.onNodeWithTag("now-playing-title").assert(hasText("Track 1"))
        compose.onNodeWithText("Artist · Album").assertIsDisplayed()
    }

    @Test
    fun aWorkWithNobodyCreditedShowsNoPerformersLine() {
        val bare = workTrack(9, "Aria", "Partita", 3, composer = null, artist = null)
        show { NowPlayingScreen(playing(bare), clock = { 0L }, actions = nowPlayingActions().copy(workOf = KotlinWorkRules::credits, onWork = { _, _ -> })) }
        compose.onNodeWithTag("now-playing-work").assertIsDisplayed()
        compose.onNodeWithTag("now-playing-performers").assertDoesNotExist()
        // No composer named: the album stands in that line.
        compose.onNodeWithText("Album").assertIsDisplayed()
        compose.onNodeWithTag("transport").assertIsDisplayed()
    }

    @Test
    fun aQueueRowOfAWorkShowsTheWorkBeforeTheArtist() {
        val state = auditPlayerState().copy(
            queue = listOf(QueueEntry(1, movement.copy(queueIndex = 0u, artist = "An Orchestra")), QueueEntry(2, sampleTrack(2, 1))),
        )
        show { QueueScreen(state, QueueScreenActions(QueueActions(onJump = {}))) }
        compose.onNodeWithText("Symphony No. 5 · An Orchestra").assertIsDisplayed()
        // A track of no work: as before.
        compose.onNodeWithTag("queue-track-1").assert(hasText("Artist"))
        compose.onAllNodesWithText("Symphony No. 5", substring = true).assertCountEquals(1)
    }

    private fun top(tag: String) = compose.onNodeWithTag(tag).fetchSemanticsNode().boundsInRoot.top
}
