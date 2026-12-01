package io.github.jamezuk.lyrionanywhere.ui

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollToIndex
import androidx.test.ext.junit.runners.AndroidJUnit4
import io.github.jamezuk.lyrionanywhere.core.Performer
import io.github.jamezuk.lyrionanywhere.core.Recording
import io.github.jamezuk.lyrionanywhere.ui.library.AlbumActions
import io.github.jamezuk.lyrionanywhere.ui.library.AlbumDetail
import io.github.jamezuk.lyrionanywhere.ui.library.AlbumScreen
import io.github.jamezuk.lyrionanywhere.ui.library.Loadable
import io.github.jamezuk.lyrionanywhere.ui.library.PagedState
import io.github.jamezuk.lyrionanywhere.ui.library.WorkActions
import io.github.jamezuk.lyrionanywhere.ui.library.WorkDetail
import io.github.jamezuk.lyrionanywhere.ui.library.WorkScreen
import io.github.jamezuk.lyrionanywhere.ui.library.WorksScreen
import io.github.jamezuk.lyrionanywhere.ui.player.NowPlayingScreen
import io.github.jamezuk.lyrionanywhere.ui.theme.LyrionTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * Classical works (issue #56) in a hostile library: overlong titles and names, hundreds of
 * works on one album, a recording with nobody named. Nothing is cut off without an ellipsis
 * and nothing breaks the layout.
 */
@RunWith(AndroidJUnit4::class)
// Real text measurement (Robolectric's legacy graphics don't measure text faithfully).
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w420dp-h1800dp")
class WorksTextFitTest {
    @get:Rule
    val compose = createComposeRule()

    private fun show(content: @Composable () -> Unit) = compose.setContent { LyrionTheme(dynamicColour = false) { content() } }

    @Test
    fun hundredsOfWorksAndOverlongTitlesNeverBreakTheAlbum() {
        val long = "Symphony ".repeat(400)
        val tracks = (1..600L).map {
            workTrack(it, "Movement $it ".repeat(if (it == 1L) 80 else 1).trim(), "$long$it", it, composer = "Composer ".repeat(100))
        }
        val groups = KotlinWorkRules.groups(tracks)
        assertEquals(600, groups.size)
        show {
            AlbumScreen(
                Loadable.Ready(AlbumDetail(sampleAlbum(7), tracks, groups)),
                AlbumActions(
                    onRetry = {}, onPlay = { _, _ -> }, onShuffle = {}, onPlayTrack = {}, onArtist = { _, _ -> }, onMore = {},
                    onPlayGroup = { _, _ -> }, onWork = { _, _ -> },
                ),
            )
        }
        compose.assertTextFits()
        // The last of them can be reached (the header, then a heading and a track for each).
        compose.onAllNodes(hasScrollToIndexAction()).onFirst().performScrollToIndex(2 * 600)
        compose.onNodeWithText("Movement 600").assertIsDisplayed()
        compose.assertTextFits()
    }

    @Test
    fun anOverlongWorkPageFits() {
        val detail = WorkDetail(
            sampleWork(2, "Partita ".repeat(300), "Composer ".repeat(200), 7),
            listOf(
                Recording(3, "Album ".repeat(300), 1975, "Performance ".repeat(100), (1..20L).map { Performer("Performer $it ".repeat(20), it) }, null),
                Recording(4, "", null, null, emptyList(), null),
            ),
        )
        show { WorkScreen(Loadable.Ready(detail), WorkActions(onRetry = {}, onAlbum = {}, onPlay = { _, _ -> }, onComposer = { _, _ -> })) }
        compose.assertTextFits()
        // No performers and no album title: still a row that says something (the page's
        // header, the Recordings heading, then the recordings).
        compose.onAllNodes(hasScrollToIndexAction()).onFirst().performScrollToIndex(3)
        compose.onNodeWithTag("recording-1").assert(hasText("Unknown album"))
        compose.assertTextFits()
    }

    @Test
    fun anOverlongWorksListFits() {
        val works = (1..30L).map { sampleWork(it, "Concerto ".repeat(200), "Composer $it ".repeat(100), albums = it.toInt()) }
        show { WorksScreen(PagedState(works, total = works.size), query = "", onQuery = {}, onWork = {}, onLoadMore = {}) }
        compose.assertTextFits()
    }

    @Test
    fun anOverlongWorkInNowPlayingFits() {
        val track = workTrack(
            9, "Movement ".repeat(200), "Opus ".repeat(500), 3,
            composer = "Composer ".repeat(100), trackArtist = "Soloist ".repeat(100), artist = null,
        )
        val state = auditPlayerState().let { it.copy(status = it.status!!.copy(current = track)) }
        show { NowPlayingScreen(state, clock = { 0L }, actions = nowPlayingActions().copy(workOf = KotlinWorkRules::credits, onWork = { _, _ -> })) }
        compose.onNodeWithTag("now-playing-work").assertIsDisplayed()
        compose.onNodeWithTag("transport").assertIsDisplayed()
        compose.assertTextFits()
    }
}
