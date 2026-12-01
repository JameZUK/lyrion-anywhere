package io.github.jamezuk.lyrionanywhere.data

import io.github.jamezuk.lyrionanywhere.core.AlbumPage
import io.github.jamezuk.lyrionanywhere.core.AlbumSort
import io.github.jamezuk.lyrionanywhere.core.ArtistPage
import io.github.jamezuk.lyrionanywhere.core.ArtistRole
import io.github.jamezuk.lyrionanywhere.core.FavouritePage
import io.github.jamezuk.lyrionanywhere.core.FolderPage
import io.github.jamezuk.lyrionanywhere.core.GenrePage
import io.github.jamezuk.lyrionanywhere.core.LibraryFilter
import io.github.jamezuk.lyrionanywhere.core.PlaylistPage
import io.github.jamezuk.lyrionanywhere.core.SearchResults
import io.github.jamezuk.lyrionanywhere.core.Track
import io.github.jamezuk.lyrionanywhere.core.TrackGroup
import io.github.jamezuk.lyrionanywhere.core.VirtualLibrary
import io.github.jamezuk.lyrionanywhere.core.WorkPage
import io.github.jamezuk.lyrionanywhere.core.YearPage
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Classical works (issue #56) in the data layer: signed out, the defaults, and the group helpers. */
class WorksRepositoryTest {
    private val noConnection = object : ConnectionSource {
        override val connection: StateFlow<Connection?> = MutableStateFlow(null)
    }

    @Test
    fun signedOutNothingIsAskedAndNothingIsShown() = runTest {
        val repo = RustLibraryRepository(noConnection)
        val out = ApiResult.Err(AppError.SignedOut)
        assertEquals(out, repo.worksAvailable(null))
        assertEquals(out, repo.works(0, 100, "symphony", LibraryFilter()))
        assertEquals(out, repo.composerWorks(7, "ab12"))
        assertEquals(out, repo.work(2))
        assertEquals(out, repo.workRecordings(2, null))
        assertEquals(out, repo.recordingTracks(2, 3, "1955"))
    }

    /** A library without works (the interface's defaults, as fakes and older hosts have): nothing new. */
    @Test
    fun aLibraryWithoutWorksSaysSo() = runTest {
        val bare = object : LibraryRepository {
            override suspend fun albums(start: Int, count: Int, sort: AlbumSort, search: String?, filter: LibraryFilter) = ApiResult.Ok(AlbumPage(0u, emptyList()))
            override suspend fun album(id: Long) = ApiResult.Ok(null)
            override suspend fun albumTracks(albumId: Long) = ApiResult.Ok(emptyList<Track>())
            override suspend fun artists(start: Int, count: Int, search: String?, filter: LibraryFilter) = ApiResult.Ok(ArtistPage(0u, emptyList()))
            override suspend fun hasRole(role: ArtistRole, libraryId: String?) = ApiResult.Ok(false)
            override suspend fun artistAlbums(artistId: Long, role: ArtistRole?) = ApiResult.Ok(emptyList<io.github.jamezuk.lyrionanywhere.core.Album>())
            override suspend fun genres(start: Int, count: Int, libraryId: String?, search: String?) = ApiResult.Ok(GenrePage(0u, emptyList()))
            override suspend fun genre(id: Long) = ApiResult.Ok(null)
            override suspend fun years(start: Int, count: Int, libraryId: String?) = ApiResult.Ok(YearPage(0u, emptyList()))
            override suspend fun musicFolder(start: Int, count: Int, folderId: Long?) = ApiResult.Ok(FolderPage(0u, emptyList()))
            override suspend fun libraries() = ApiResult.Ok(emptyList<VirtualLibrary>())
            override suspend fun favourites(start: Int, count: Int, itemId: String?) = ApiResult.Ok(FavouritePage("", 0u, emptyList()))
            override suspend fun playlists(start: Int, count: Int) = ApiResult.Ok(PlaylistPage(0u, emptyList()))
            override suspend fun playlistTracks(playlistId: Long) = ApiResult.Ok(emptyList<Track>())
            override suspend fun search(term: String, count: Int) = ApiResult.Ok(SearchResults(emptyList(), emptyList(), emptyList()))
        }
        assertEquals(ApiResult.Ok(false), bare.worksAvailable(null))
        assertEquals(ApiResult.Ok(WorkPage(0u, emptyList())), bare.works(0, 100))
        assertEquals(ApiResult.Ok(emptyList<Any>()), bare.composerWorks(7, null))
        assertEquals(ApiResult.Ok(null), bare.work(2))
        assertEquals(ApiResult.Ok(emptyList<Any>()), bare.workRecordings(2, null))
        assertEquals(ApiResult.Ok(emptyList<Any>()), bare.recordingTracks(2, 3, null))
    }

    private fun track(id: Long?, work: String? = null) = Track(
        id, "T", null, null, null, null, null, null, null, null, null, null, null, null, null, work = work,
    )

    /** Nothing to group, or a track of no work: answered here, without the Rust library. */
    @Test
    fun theRustRulesAreNotAskedAboutNothing() {
        assertTrue(RustWorkRules.groups(emptyList()).isEmpty())
        assertNull(RustWorkRules.credits(track(1)))
        assertNull(RustWorkRules.credits(track(1, "   ")))
    }

    private fun g(start: UInt, count: UInt, work: String? = "W", grouping: String? = null) =
        TrackGroup(work, 1, grouping, null, null, start, count)

    @Test
    fun onlyGroupsThatTileTheTracksExactlyAreDrawn() {
        val ok = listOf(g(0u, 2u), g(2u, 1u, work = null))
        assertEquals(ok, drawableGroups(ok, 3))
        assertTrue(drawableGroups(emptyList(), 3).isEmpty())
        for (bad in listOf(
            listOf(g(0u, 2u)),
            listOf(g(0u, 2u), g(1u, 2u)),
            listOf(g(0u, 1u), g(2u, 1u)),
            listOf(g(0u, 4u)),
            listOf(g(0u, 0u), g(0u, 3u)),
            listOf(g(UInt.MAX_VALUE, UInt.MAX_VALUE)),
            listOf(g(0u, 3u), g(3u, UInt.MAX_VALUE)),
        )) {
            assertTrue("$bad", drawableGroups(bad, 3).isEmpty())
        }
    }

    @Test
    fun aGroupsTrackIdsAreItsOwnLibraryTracksInOrder() {
        val tracks = listOf(track(5), track(null), track(-2), track(9), track(11))
        assertEquals(listOf(5L, 9L), groupTrackIds(tracks, g(0u, 4u)))
        assertEquals(listOf(11L), groupTrackIds(tracks, g(4u, 1u)))
        assertTrue(groupTrackIds(tracks, g(4u, 2u)).isEmpty())
        assertTrue(groupTrackIds(tracks, g(UInt.MAX_VALUE, 1u)).isEmpty())
        assertTrue(groupTrackIds(emptyList(), g(0u, 1u)).isEmpty())
    }

    @Test
    fun headingsAreTheWorkElseTheGroupingAndBlankIsNothing() {
        assertEquals("W", g(0u, 1u).heading)
        assertNull(g(0u, 1u).subheading)
        val both = g(0u, 1u, work = "Opera", grouping = "Act 1")
        assertEquals("Opera", both.heading)
        assertEquals("Act 1", both.subheading)
        val grouping = g(0u, 1u, work = null, grouping = "Preludes")
        assertEquals("Preludes", grouping.heading)
        assertNull(grouping.subheading)
        assertTrue(grouping.headed)
        val blank = g(0u, 1u, work = " ", grouping = "")
        assertFalse(blank.headed)
        assertNull(blank.heading)
        assertNull(blank.subheading)
    }
}
