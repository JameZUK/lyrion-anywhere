package io.github.jamezuk.lyrionanywhere.ui

import androidx.test.ext.junit.runners.AndroidJUnit4
import io.github.jamezuk.lyrionanywhere.core.LibraryFilter
import io.github.jamezuk.lyrionanywhere.core.Performer
import io.github.jamezuk.lyrionanywhere.core.Placement
import io.github.jamezuk.lyrionanywhere.core.Recording
import io.github.jamezuk.lyrionanywhere.core.Selection
import io.github.jamezuk.lyrionanywhere.core.Track
import io.github.jamezuk.lyrionanywhere.core.TrackGroup
import io.github.jamezuk.lyrionanywhere.core.Work
import io.github.jamezuk.lyrionanywhere.core.WorkCredits
import io.github.jamezuk.lyrionanywhere.core.WorkPage
import io.github.jamezuk.lyrionanywhere.data.ApiResult
import io.github.jamezuk.lyrionanywhere.data.AppError
import io.github.jamezuk.lyrionanywhere.data.DefaultPlayer
import io.github.jamezuk.lyrionanywhere.data.LibraryRepository
import io.github.jamezuk.lyrionanywhere.data.WorkRules
import io.github.jamezuk.lyrionanywhere.data.drawableGroups
import io.github.jamezuk.lyrionanywhere.data.groupTrackIds
import io.github.jamezuk.lyrionanywhere.data.headed
import io.github.jamezuk.lyrionanywhere.data.heading
import io.github.jamezuk.lyrionanywhere.data.subheading
import io.github.jamezuk.lyrionanywhere.ui.library.AlbumDetail
import io.github.jamezuk.lyrionanywhere.ui.library.AlbumRow
import io.github.jamezuk.lyrionanywhere.ui.library.AlbumViewModel
import io.github.jamezuk.lyrionanywhere.ui.library.ComposerWorksViewModel
import io.github.jamezuk.lyrionanywhere.ui.library.Loadable
import io.github.jamezuk.lyrionanywhere.ui.library.SearchViewModel
import io.github.jamezuk.lyrionanywhere.ui.library.WorkDetail
import io.github.jamezuk.lyrionanywhere.ui.library.WorkMessage
import io.github.jamezuk.lyrionanywhere.ui.library.WorkViewModel
import io.github.jamezuk.lyrionanywhere.ui.library.WorksAccess
import io.github.jamezuk.lyrionanywhere.ui.library.WorksAvailabilityViewModel
import io.github.jamezuk.lyrionanywhere.ui.library.WorksRow
import io.github.jamezuk.lyrionanywhere.ui.library.WorksViewModel
import io.github.jamezuk.lyrionanywhere.ui.library.worksRows
import io.github.jamezuk.lyrionanywhere.ui.player.PlayerMessage
import io.github.jamezuk.lyrionanywhere.ui.player.PlayerViewModel
import io.github.jamezuk.lyrionanywhere.ui.player.UpNext
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import kotlin.random.Random

// Classical works (issue #56): the rules' double against the shared vectors, the album's
// rows, and the view models (availability, paging and search, a work's recordings, playing
// exactly a group's or a recording's tracks).

fun sampleWork(id: Long, title: String = "Work $id", composer: String? = "A Composer", composerId: Long? = 7, albums: Int = 1) =
    Work(id, title, composer, composerId, albums.toUInt(), "music/w$id/cover")

/** A library with works (a [FakeLibrary] for everything else). */
class WorksLibrary(val base: FakeLibrary = FakeLibrary()) : LibraryRepository by base {
    var available: ApiResult<Boolean> = ApiResult.Ok(true)
    val availableCalls = mutableListOf<String?>()
    var availableThrows = false
    var availableGate: CompletableDeferred<Unit>? = null

    override suspend fun worksAvailable(libraryId: String?): ApiResult<Boolean> {
        availableCalls += libraryId
        availableGate?.await()
        if (availableThrows) throw IllegalStateException("broken")
        return available
    }

    var all: List<Work> = (1..250L).map { sampleWork(it, composer = "Composer ${(it - 1) / 10}") }
    var worksFail: AppError? = null
    val worksCalls = mutableListOf<Triple<Int, String?, LibraryFilter>>()

    override suspend fun works(start: Int, count: Int, search: String?, filter: LibraryFilter): ApiResult<WorkPage> {
        worksCalls += Triple(start, search, filter)
        worksFail?.let { return ApiResult.Err(it) }
        val matching = all.filter { search == null || it.title.contains(search, ignoreCase = true) }
        return ApiResult.Ok(WorkPage(matching.size.toUInt(), matching.drop(start).take(count)))
    }

    var composer: ApiResult<List<Work>> = ApiResult.Ok(listOf(sampleWork(2), sampleWork(3)))
    val composerCalls = mutableListOf<Pair<Long, String?>>()

    override suspend fun composerWorks(artistId: Long, libraryId: String?): ApiResult<List<Work>> {
        composerCalls += artistId to libraryId
        return composer
    }

    var one: ApiResult<Work?> = ApiResult.Ok(sampleWork(2, "Goldberg Variations", "B Composer", 8, albums = 2))
    var recordings: ApiResult<List<Recording>> = ApiResult.Ok(TWO_PERFORMANCES)
    val recordingCalls = mutableListOf<Pair<Long, String?>>()

    override suspend fun work(workId: Long) = one

    override suspend fun workRecordings(workId: Long, libraryId: String?): ApiResult<List<Recording>> {
        recordingCalls += workId to libraryId
        return recordings
    }

    /** Each recording's tracks, by (album, performance). */
    var tracksOf: (Long, Long, String?) -> ApiResult<List<Track>> = { _, album, performance ->
        ApiResult.Ok(
            when (album to performance) {
                3L to null -> listOf(workTrack(31, "Aria", "Goldberg Variations", 2), workTrack(32, "Variation 1", "Goldberg Variations", 2))
                1L to "1955" -> listOf(workTrack(11, "Aria", "Goldberg Variations", 2, performance = "1955"), workTrack(12, "Variation 1", "Goldberg Variations", 2, performance = "1955"))
                1L to "1981" -> listOf(workTrack(13, "Aria", "Goldberg Variations", 2, performance = "1981"), workTrack(14, "Variation 1", "Goldberg Variations", 2, performance = "1981"))
                else -> emptyList()
            },
        )
    }
    val trackCalls = mutableListOf<Triple<Long, Long, String?>>()

    /** Whole albums read: a recording is never played as its whole album. */
    val albumTrackCalls = mutableListOf<Long>()

    override suspend fun albumTracks(albumId: Long): ApiResult<List<Track>> {
        albumTrackCalls += albumId
        return base.albumTracks(albumId)
    }

    override suspend fun recordingTracks(workId: Long, albumId: Long, performance: String?): ApiResult<List<Track>> {
        trackCalls += Triple(workId, albumId, performance)
        return tracksOf(workId, albumId, performance)
    }

    companion object {
        /** One album with a recording of its own, and one album holding two performances. */
        val TWO_PERFORMANCES = listOf(
            Recording(3, "Goldberg Variations", 1975, null, listOf(Performer("A Pianist", 4)), "music/3/cover"),
            Recording(1, "Two Performances", 2002, "1955", listOf(Performer("A Pianist", 4)), null),
            Recording(1, "Two Performances", 2002, "1981", listOf(Performer("A Pianist", 4)), null),
        )
    }
}

/** The double is the shared rule: it passes every shared vector, as the Rust and web code do. */
@RunWith(AndroidJUnit4::class)
@Config(sdk = [35])
class WorkRulesVectorsTest {
    @Test
    fun theDoubleGroupsAsTheSharedVectorsSay() {
        val cases = WorkVectors.groups
        assertTrue("the vectors went missing", cases.size >= 7)
        for (c in cases) assertEquals(c.name, c.want, KotlinWorkRules.groups(c.tracks))
    }

    @Test
    fun theDoubleCreditsAsTheSharedVectorsSay() {
        val cases = WorkVectors.credits
        assertTrue("the vectors went missing", cases.size >= 5)
        for (c in cases) assertEquals(c.name, c.want, KotlinWorkRules.credits(c.track))
    }

    @Test
    fun theVectorsAlbumsDrawEveryTrackOnceUnderTheRightHeading() {
        for (c in WorkVectors.groups) {
            val d = AlbumDetail(sampleAlbum(1), c.tracks, KotlinWorkRules.groups(c.tracks))
            val rows = d.rows
            assertEquals(c.name, c.tracks.indices.toList(), rows.filterIsInstance<AlbumRow.TrackItem>().map { it.index })
            assertEquals(c.name, c.want.count { it.headed }, rows.count { it is AlbumRow.GroupHeading })
            // Each track is under its own group's heading (or none, for a plain run).
            var under: TrackGroup? = null
            for (r in rows) {
                when (r) {
                    is AlbumRow.GroupHeading -> under = r.group
                    is AlbumRow.Break -> under = null
                    is AlbumRow.TrackItem -> {
                        // An album with no groups at all has no headings over anything.
                        val own = c.want.firstOrNull { r.index.toUInt() in it.start until it.start + it.count }
                        assertEquals(c.name, own?.takeIf { it.headed }, under)
                    }
                    is AlbumRow.DiscHeading -> {}
                }
            }
        }
    }
}

/** The album's rows, and what the group helpers make of anything they are given. */
class WorkRowsTest {
    private val tracks = listOf(
        workTrack(1, "I. Allegro", "Symphony No. 5", 2, composer = "A Composer"),
        workTrack(2, "II. Andante", "Symphony No. 5", 2, composer = "A Composer"),
        workTrack(3, "Nocturne", composer = "C Composer"),
        workTrack(4, "Prelude No. 4", grouping = "Preludes, Op. 28", composer = "C Composer"),
        workTrack(5, "Prelude No. 15", grouping = "Preludes, Op. 28", composer = "C Composer"),
        workTrack(6, "Scene 1", "Opera", 5, grouping = "Act 1"),
    )

    @Test
    fun anAlbumWithGroupsShowsHeadingsBreaksAndTracksInOrder() {
        val groups = KotlinWorkRules.groups(tracks)
        val rows = AlbumDetail(sampleAlbum(1), tracks, groups).rows
        assertEquals(
            listOf("H:Symphony No. 5", "T1", "T2", "B", "T3", "H:Preludes, Op. 28", "T4", "T5", "H:Opera", "T6"),
            rows.map {
                when (it) {
                    is AlbumRow.GroupHeading -> "H:${it.group.heading}"
                    is AlbumRow.TrackItem -> "T${it.track.id}"
                    is AlbumRow.Break -> "B"
                    is AlbumRow.DiscHeading -> "D${it.number}"
                }
            },
        )
        // The grouping goes beneath a work; on its own it is the heading.
        assertEquals("Act 1", groups.last().subheading)
        assertNull(groups[2].subheading)
        // Each group plays exactly its tracks, in order.
        val d = AlbumDetail(sampleAlbum(1), tracks, groups)
        assertEquals(listOf(listOf(1L, 2L), listOf(3L), listOf(4L, 5L), listOf(6L)), groups.map { d.trackIds(it) })
        // Keys are unique (the list would refuse repeats).
        assertEquals(rows.size, rows.map { it.key }.toSet().size)
    }

    @Test
    fun anAlbumWithoutGroupsIsDrawnExactlyAsBefore() {
        // Before works, the page drew each disc's heading (numbered discs only), then its tracks.
        for (list in listOf(
            listOf(sampleTrack(1), sampleTrack(2)),
            listOf(sampleTrack(1, disc = 1), sampleTrack(2, disc = 2), sampleTrack(3, disc = 1)),
            emptyList(),
        )) {
            val groups = KotlinWorkRules.groups(list)
            assertTrue(groups.isEmpty())
            val d = AlbumDetail(sampleAlbum(1), list, groups)
            val before = d.discs.flatMap { disc ->
                listOfNotNull(disc.number?.let { "D$it" }) + disc.tracks.map { "T${it.id}" }
            }
            val now = d.rows.map {
                when (it) {
                    is AlbumRow.DiscHeading -> "D${it.number}"
                    is AlbumRow.TrackItem -> "T${it.track.id}"
                    else -> "group row in an album without groups"
                }
            }
            assertEquals(before, now)
        }
    }

    @Test
    fun aWorkCarriedOnToTheNextDiscIsHeadedAgain() {
        val list = listOf(
            workTrack(1, "I", "Opera", 5, disc = 1),
            workTrack(2, "II", "Opera", 5, disc = 2),
            workTrack(3, "Encore", disc = 2),
        )
        val rows = AlbumDetail(sampleAlbum(1), list, KotlinWorkRules.groups(list)).rows
        val headings = rows.filterIsInstance<AlbumRow.GroupHeading>()
        assertEquals(listOf(false, true), headings.map { it.continued })
        assertEquals(listOf("D1", "H", "T1", "D2", "H", "T2", "B", "T3"), rows.map {
            when (it) {
                is AlbumRow.DiscHeading -> "D${it.number}"
                is AlbumRow.GroupHeading -> "H"
                is AlbumRow.Break -> "B"
                is AlbumRow.TrackItem -> "T${it.track.id}"
            }
        })
        // Opening the album at the work goes to its first heading, not the repeat.
        assertEquals(1, AlbumDetail(sampleAlbum(1), list, KotlinWorkRules.groups(list)).rowOfWork(5, null))
    }

    @Test
    fun openingAtAWorkFindsTheRightPerformance() {
        val list = listOf(
            workTrack(1, "Aria", "Goldberg", 1, performance = "1955"),
            workTrack(2, "Aria", "Goldberg", 1, performance = "1981"),
        )
        val d = AlbumDetail(sampleAlbum(1), list, KotlinWorkRules.groups(list))
        assertEquals(0, d.rowOfWork(1, "1955"))
        assertEquals(2, d.rowOfWork(1, "1981"))
        // A performance it doesn't have: the work's first group. A work it doesn't have: nowhere.
        assertEquals(0, d.rowOfWork(1, "2001"))
        assertNull(d.rowOfWork(9, null))
    }

    @Test
    fun groupsThatDontFitTheTracksAreNotDrawn() {
        fun g(start: UInt, count: UInt, work: String? = "W") = TrackGroup(work, 1, null, null, null, start, count)
        val ok = listOf(g(0u, 2u), g(2u, 1u))
        assertEquals(ok, drawableGroups(ok, 3))
        for (bad in listOf(
            listOf(g(0u, 2u)), // leaves a track out
            listOf(g(0u, 2u), g(1u, 2u)), // overlap
            listOf(g(0u, 1u), g(2u, 1u)), // gap
            listOf(g(0u, 4u)), // past the end
            listOf(g(0u, 0u), g(0u, 3u)), // empty group
            listOf(g(1u, 2u), g(0u, 1u)), // out of order
            listOf(g(UInt.MAX_VALUE, UInt.MAX_VALUE)),
            listOf(g(0u, UInt.MAX_VALUE)),
        )) {
            assertTrue("$bad", drawableGroups(bad, 3).isEmpty())
            assertTrue(AlbumDetail(sampleAlbum(1), List(3) { sampleTrack(it + 1L) }, bad).rows.none { it !is AlbumRow.TrackItem })
        }
        // The ids of a group that doesn't fit: none, never a crash.
        val three = List(3) { sampleTrack(it + 1L) }
        assertTrue(groupTrackIds(three, g(2u, 5u)).isEmpty())
        assertTrue(groupTrackIds(three, g(UInt.MAX_VALUE, 1u)).isEmpty())
        assertTrue(groupTrackIds(three, g(1u, 0u)).isEmpty())
        // Tracks without a library id (or with a nonsense one) are never sent.
        val odd = listOf(sampleTrack(1).copy(id = null), sampleTrack(2).copy(id = -4), sampleTrack(3))
        assertEquals(listOf(3L), groupTrackIds(odd, g(0u, 3u)))
    }

    @Test
    fun blankHeadingsAreNoHeadings() {
        val list = List(3) { sampleTrack(it + 1L) }
        val blank = listOf(TrackGroup("   ", 3, "", "Someone", "1955", 0u, 3u))
        val d = AlbumDetail(sampleAlbum(1), list, blank)
        assertTrue(d.rows.none { it is AlbumRow.GroupHeading })
        assertFalse(blank.single().headed)
        assertNull(blank.single().heading)
    }

    @Test
    fun anyTagsAtAllGiveRowsWithEveryTrackOnceAndUniqueKeys() {
        // Robustness: random works, groupings, performances and discs, as a hostile library might tag them.
        val rnd = Random(56)
        repeat(300) {
            val n = rnd.nextInt(0, 60)
            val list = (0 until n).map { i ->
                workTrack(
                    i + 1L,
                    "T$i",
                    work = if (rnd.nextInt(3) > 0) listOf("W", " ", "", "Ω ".repeat(rnd.nextInt(1, 50))).random(rnd) else null,
                    workId = if (rnd.nextBoolean()) rnd.nextLong(-2, 4) else null,
                    grouping = if (rnd.nextInt(4) == 0) listOf("G", "  ", "Act ${rnd.nextInt(2)}").random(rnd) else null,
                    performance = if (rnd.nextInt(5) == 0) "P${rnd.nextInt(2)}" else null,
                    disc = if (rnd.nextInt(4) == 0) rnd.nextInt(1, 4) else null,
                )
            }
            val groups = KotlinWorkRules.groups(list)
            if (groups.isNotEmpty()) assertEquals(groups, drawableGroups(groups, list.size))
            val rows = AlbumDetail(sampleAlbum(1), list, groups).rows
            assertEquals(list.indices.toSet(), rows.filterIsInstance<AlbumRow.TrackItem>().map { it.index }.toSet())
            assertEquals(list.size, rows.count { it is AlbumRow.TrackItem })
            assertEquals(rows.size, rows.map { it.key }.toSet().size)
            groups.forEach { g -> assertEquals(g.count.toInt(), AlbumDetail(sampleAlbum(1), list, groups).trackIds(g).size) }
        }
    }

    @Test
    fun theWorksListHasAHeadingWhereTheComposerChanges() {
        val works = listOf(
            sampleWork(1, "Concerto", "A Composer"),
            sampleWork(2, "Symphony", "a composer "),
            sampleWork(3, "Sonata", null),
            sampleWork(4, "Suite", "  "),
            sampleWork(5, "Goldberg Variations", "B Composer"),
        )
        val rows = worksRows(works)
        assertEquals(
            listOf("C:A Composer", "W1", "W2", "C:", "W3", "W4", "C:B Composer", "W5"),
            rows.map { if (it is WorksRow.Composer) "C:${it.name}" else "W${(it as WorksRow.Item).work.id}" },
        )
        assertEquals(rows.size, rows.map { it.key }.toSet().size)
        assertTrue(worksRows(emptyList()).isEmpty())
    }
}

class WorksViewModelTest : MainDispatcherTest() {
    @Test
    fun worksShowOnlyWhenTheServerSaysSoForTheChosenLibrary() = runTest(dispatcher) {
        val library = WorksLibrary()
        val lib = MutableStateFlow<String?>(null)
        val vm = WorksAvailabilityViewModel(library, lib)
        assertEquals(WorksAccess(true, null), vm.state.value)
        // Another library: hidden until it answers, then that library's answer.
        library.available = ApiResult.Ok(false)
        lib.value = "ab12"
        assertEquals(WorksAccess(false, "ab12"), vm.state.value)
        assertEquals(listOf(null, "ab12"), library.availableCalls)
        library.available = ApiResult.Ok(true)
        vm.refresh()
        assertEquals(WorksAccess(true, "ab12"), vm.state.value)
    }

    @Test
    fun worksAreHiddenOnAnyErrorAndNeverCrash() = runTest(dispatcher) {
        val library = WorksLibrary()
        val vm = WorksAvailabilityViewModel(library)
        assertTrue(vm.state.value.available)
        // An old plugin refuses the query; LMS 8 has no works; the network fails; a bug throws.
        for (err in listOf(AppError.Forbidden("not allowed"), AppError.Server(500, "unknown command"), AppError.Offline())) {
            library.available = ApiResult.Err(err)
            vm.refresh()
            assertFalse(vm.state.value.available)
            library.available = ApiResult.Ok(true)
            vm.refresh()
        }
        library.availableThrows = true
        vm.refresh()
        assertFalse(vm.state.value.available)
        // A library without the feature at all (the interface's default): no works.
        assertFalse(WorksAvailabilityViewModel(FakeLibrary()).state.value.available)
    }

    @Test
    fun anAnswerForALibraryNoLongerChosenIsDropped() = runTest(dispatcher) {
        val library = WorksLibrary()
        val lib = MutableStateFlow<String?>("ab12")
        library.availableGate = CompletableDeferred()
        val vm = WorksAvailabilityViewModel(library, lib)
        lib.value = "cd34"
        library.available = ApiResult.Ok(false)
        library.availableGate!!.complete(Unit)
        assertEquals(WorksAccess(false, "cd34"), vm.state.value)
    }

    @Test
    fun worksArePagedInLmsOrder() = runTest(dispatcher) {
        val library = WorksLibrary()
        val vm = WorksViewModel(library, MutableStateFlow("ab12"))
        assertEquals(100, vm.state.value.items.size)
        assertEquals(LibraryFilter(libraryId = "ab12"), library.worksCalls.last().third)
        vm.loadMore()
        vm.loadMore()
        assertEquals(250, vm.state.value.items.size)
        assertTrue(vm.state.value.endReached)
        assertEquals(listOf(0, 100, 200), library.worksCalls.map { it.first })
        assertEquals(library.all, vm.state.value.items)
        vm.loadMore()
        assertEquals(3, library.worksCalls.size)
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun searchingWorksStartsOverAfterAPause() = runTest(dispatcher) {
        val library = WorksLibrary()
        val vm = WorksViewModel(library)
        vm.onQueryChange("work 1")
        vm.onQueryChange("  work 12 ")
        advanceTimeBy(SearchViewModel.DEBOUNCE_MS + 1)
        assertEquals(listOf<String?>(null, "work 12"), library.worksCalls.map { it.second })
        assertEquals(listOf(12L) + (120L..129L), vm.state.value.items.map { it.id })
        // Overlong text is cut, never sent whole.
        vm.onQueryChange("x".repeat(5000))
        assertEquals(200, vm.query.value.length)
    }

    @Test
    fun aWorksListThatFailsSaysSoAndRetries() = runTest(dispatcher) {
        val library = WorksLibrary().apply { worksFail = AppError.Offline() }
        val vm = WorksViewModel(library)
        assertTrue(vm.state.value.failedEmpty)
        library.worksFail = null
        vm.retry()
        assertEquals(100, vm.state.value.items.size)
        // A server repeating itself can't keep the list asking.
        val stuck = object : LibraryRepository by WorksLibrary() {
            override suspend fun works(start: Int, count: Int, search: String?, filter: LibraryFilter) =
                ApiResult.Ok(WorkPage(100_000u, (1..100L).map { sampleWork(it) }))
        }
        val again = WorksViewModel(stuck)
        again.loadMore()
        assertTrue(again.state.value.endReached)
        assertEquals(100, again.state.value.items.size)
    }

    @Test
    fun aWorksPageListsEachRecordingIncludingTwoPerformancesOnOneAlbum() = runTest(dispatcher) {
        val library = WorksLibrary()
        val vm = WorkViewModel(library, 2, "ab12") { _, _ -> }
        val d = (vm.state.value as Loadable.Ready).value
        assertEquals("Goldberg Variations", d.work?.title)
        assertEquals(3, d.recordings.size)
        assertEquals(listOf(3L, 1L, 1L), d.recordings.map { it.albumId })
        assertEquals(listOf(null, "1955", "1981"), d.recordings.map { it.performance })
        assertEquals(listOf(2L to "ab12"), library.recordingCalls)
    }

    @Test
    fun aRecordingPlaysExactlyItsTracksInOrder() = runTest(dispatcher) {
        val library = WorksLibrary()
        val played = mutableListOf<Pair<List<Long>, Placement>>()
        val vm = WorkViewModel(library, 2, null) { ids, p -> played += ids to p }
        val recordings = WorksLibrary.TWO_PERFORMANCES
        vm.playRecording(recordings[0], Placement.PLAY_NOW)
        vm.playRecording(recordings[2], Placement.PLAY_NEXT)
        vm.playRecording(recordings[1], Placement.ADD_TO_QUEUE)
        assertEquals(
            listOf(listOf(31L, 32L) to Placement.PLAY_NOW, listOf(13L, 14L) to Placement.PLAY_NEXT, listOf(11L, 12L) to Placement.ADD_TO_QUEUE),
            played,
        )
        assertEquals(listOf(Triple(2L, 3L, null), Triple(2L, 1L, "1981"), Triple(2L, 1L, "1955")), library.trackCalls)
        // Only the recording's own tracks (the shared code picks them out of the album): never the whole album.
        assertTrue(library.albumTrackCalls.isEmpty())
    }

    @Test
    fun aRecordingOnAnAlbumWithOtherMusicPlaysOnlyWhatItsTracksAre() = runTest(dispatcher) {
        // The album holds another work and a plain track too; recordingTracks answers this
        // work's tracks of this performance, and exactly those are played.
        val library = WorksLibrary().apply {
            base.tracks = listOf(workTrack(1, "Other", "Other work", 9), workTrack(2, "Aria", "Goldberg Variations", 2, performance = "1955"), sampleTrack(3))
            tracksOf = { _, _, _ -> ApiResult.Ok(listOf(workTrack(2, "Aria", "Goldberg Variations", 2, performance = "1955"))) }
        }
        val played = mutableListOf<List<Long>>()
        val vm = WorkViewModel(library, 2, null) { ids, _ -> played += ids }
        vm.playRecording(WorksLibrary.TWO_PERFORMANCES[1], Placement.PLAY_NOW)
        assertEquals(listOf(listOf(2L)), played)
        assertEquals(listOf(Triple(2L, 1L, "1955")), library.trackCalls)
    }

    @Test
    fun aRecordingWithNothingToPlayOrThatFailsSaysSo() = runTest(dispatcher) {
        val library = WorksLibrary()
        val played = mutableListOf<List<Long>>()
        val vm = WorkViewModel(library, 2, null) { ids, _ -> played += ids }
        val messages = mutableListOf<WorkMessage>()
        val job = launch { vm.messages.collect { messages += it } }
        // No tracks, or none with a library id.
        library.tracksOf = { _, _, _ -> ApiResult.Ok(listOf(sampleTrack(1).copy(id = null), sampleTrack(2).copy(id = 0))) }
        vm.playRecording(WorksLibrary.TWO_PERFORMANCES[0], Placement.PLAY_NOW)
        library.tracksOf = { _, _, _ -> ApiResult.Err(AppError.Offline()) }
        vm.playRecording(WorksLibrary.TWO_PERFORMANCES[0], Placement.PLAY_NOW)
        assertEquals(listOf(WorkMessage.NothingToPlay, WorkMessage.Failed(AppError.Offline())), messages)
        assertTrue(played.isEmpty())
        job.cancel()
    }

    @Test
    fun aWorkThatFailsOrIsMissingSaysSo() = runTest(dispatcher) {
        val library = WorksLibrary().apply { one = ApiResult.Err(AppError.Offline()) }
        val vm = WorkViewModel(library, 2, null) { _, _ -> }
        assertEquals(Loadable.Failed(AppError.Offline()), vm.state.value)
        library.one = ApiResult.Ok(sampleWork(2))
        library.recordings = ApiResult.Err(AppError.Server(500, "x"))
        vm.load()
        assertEquals(Loadable.Failed(AppError.Server(500, "x")), vm.state.value)
        library.one = ApiResult.Ok(null)
        library.recordings = ApiResult.Ok(emptyList())
        vm.load()
        assertEquals(Loadable.Ready(WorkDetail(null, emptyList())), vm.state.value)
    }

    @Test
    fun aComposersWorksAreReadOnlyWhileWorksCanBeBrowsed() = runTest(dispatcher) {
        val library = WorksLibrary()
        val access = MutableStateFlow(WorksAccess.NONE)
        val vm = ComposerWorksViewModel(library, 7, access)
        assertTrue(vm.works.value.isEmpty())
        assertTrue(library.composerCalls.isEmpty())
        access.value = WorksAccess(true, "ab12")
        assertEquals(listOf(2L, 3L), vm.works.value.map { it.id })
        assertEquals(listOf(7L to "ab12"), library.composerCalls)
        // An error is no section, never a crash; and gone again when works go.
        library.composer = ApiResult.Err(AppError.Offline())
        access.value = WorksAccess(true, null)
        assertTrue(vm.works.value.isEmpty())
        library.composer = ApiResult.Ok(listOf(sampleWork(2)))
        access.value = WorksAccess(true, "cd34")
        assertEquals(1, vm.works.value.size)
        access.value = WorksAccess(false, "cd34")
        assertTrue(vm.works.value.isEmpty())
    }

    @Test
    fun theAlbumPageGroupsItsTracksWithTheSharedRule() = runTest(dispatcher) {
        val library = FakeLibrary().apply {
            tracks = listOf(
                workTrack(1, "I. Allegro", "Symphony No. 5", 2, composer = "A Composer"),
                workTrack(2, "II. Andante", "Symphony No. 5", 2, composer = "A Composer"),
                workTrack(3, "Encore"),
            )
        }
        val d = (AlbumViewModel(library, 7, KotlinWorkRules).state.value as Loadable.Ready).value
        assertEquals(KotlinWorkRules.groups(library.tracks), d.groups)
        assertEquals(listOf(1L, 2L), d.trackIds(d.groups[0]))
        // A plain album has no groups.
        library.tracks = listOf(sampleTrack(1), sampleTrack(2))
        assertTrue((AlbumViewModel(library, 7, KotlinWorkRules).state.value as Loadable.Ready).value.groups.isEmpty())
    }

    @Test
    fun aRuleThatFailsOrAnswersNonsenseLeavesThePlainAlbum() = runTest(dispatcher) {
        val library = FakeLibrary()
        val throwing = object : WorkRules {
            override fun groups(tracks: List<Track>): List<TrackGroup> = throw IllegalStateException("panic")
            override fun credits(track: Track): WorkCredits? = null
        }
        val nonsense = object : WorkRules {
            override fun groups(tracks: List<Track>) = listOf(TrackGroup("W", 1, null, null, null, 5u, 900u))
            override fun credits(track: Track): WorkCredits? = null
        }
        for (rules in listOf(throwing, nonsense)) {
            val s = AlbumViewModel(library, 7, rules).state.value
            assertTrue(s is Loadable.Ready)
            assertTrue((s as Loadable.Ready).value.groups.isEmpty())
            assertEquals(library.tracks, s.value.tracks)
        }
    }
}

/** Playing exactly a work's or a recording's tracks, by id, on the selected player. */
class EnqueueTracksTest : MainDispatcherTest() {
    private val me = "aa:00:00:00:00:02"
    private val vms = mutableListOf<PlayerViewModel>()

    private fun setup(size: Int = 5, current: Int = 1): Pair<PlayerViewModel, FakePlayers> {
        val players = FakePlayers()
        players.queueTracks = (0 until size).map { sampleTrack(it + 1L, it) }
        players.statusResult = ApiResult.Ok(sampleStatus().copy(queueIndex = current.toUInt(), queueLength = size.toUInt(), current = sampleTrack(current + 1L, current)))
        val settings = FakeSettings()
        settings.state.update { it.copy(defaultPlayer = DefaultPlayer.LAST_USED, selectedPlayerId = me) }
        val vm = PlayerViewModel(players, FakeEvents(), settings) { 0L }
        vms += vm
        vm.start()
        vm.loadQueue()
        players.commands.clear()
        return vm to players
    }

    private fun vmTest(body: suspend TestScope.() -> Unit) = runTest(dispatcher) {
        try {
            body()
        } finally {
            vms.forEach { it.close() }
        }
    }

    @Test
    fun playReplacesTheQueueWithExactlyTheTracksInOrder() = vmTest {
        val (vm, players) = setup()
        vm.enqueueTracks(listOf(31, 32, 33), Placement.PLAY_NOW)
        assertEquals(listOf("tracks [31, 32, 33] PLAY_NOW $me"), players.commands)
    }

    @Test
    fun playNextPutsThemInOrderRightAfterTheCurrentTrack() = vmTest {
        val (vm, players) = setup()
        // LMS puts an inserted list, in order, right after the current track.
        players.onEnqueueTracks = { ids, placement ->
            if (placement == Placement.PLAY_NEXT) {
                val s = (players.statusResult as ApiResult.Ok).value
                val q = players.queueTracks.toMutableList()
                q.addAll(s.queueIndex!!.toInt() + 1, ids.map { sampleTrack(it) })
                players.queueTracks = q
                players.statusResult = ApiResult.Ok(s.copy(queueLength = q.size.toUInt()))
            }
        }
        vm.enqueueTracks(listOf(31, 32, 33), Placement.PLAY_NEXT)
        // One command: the list goes in whole.
        assertEquals(listOf("tracks [31, 32, 33] PLAY_NEXT $me"), players.commands)
        assertEquals(listOf(1L, 2L, 31L, 32L, 33L, 3L, 4L, 5L), players.queueTracks.map { it.id })
        // They are this device's Play next: Up next, in order.
        assertEquals(UpNext(1, listOf(31L, 32L, 33L)), vm.state.value.upNext)
    }

    @Test
    fun addToQueuePutsThemAtTheEndInOrder() = vmTest {
        val (vm, players) = setup()
        vm.enqueueTracks(listOf(31, 32, 33), Placement.ADD_TO_QUEUE)
        assertEquals(listOf("tracks [31, 32, 33] ADD_TO_QUEUE $me"), players.commands)
    }

    @Test
    fun nothingIsSentWithoutAPlayerOrTracksAndNonsenseIdsNeverLeave() = vmTest {
        val (vm, players) = setup()
        vm.enqueueTracks(emptyList(), Placement.PLAY_NOW)
        vm.enqueueTracks(listOf(0, -5), Placement.ADD_TO_QUEUE)
        assertTrue(players.commands.isEmpty())
        vm.enqueueTracks(listOf(-1, 7, 0, 8), Placement.PLAY_NOW)
        assertEquals(listOf("tracks [7, 8] PLAY_NOW $me"), players.commands)
        // A huge list is bounded.
        players.commands.clear()
        vm.enqueueTracks((1L..5000L).toList(), Placement.PLAY_NOW)
        assertEquals("tracks ${(1L..PlayerViewModel.MAX_TRACK_LIST.toLong()).toList()} PLAY_NOW $me", players.commands.single())
        // No player chosen: says so, sends nothing.
        val players2 = FakePlayers()
        val settings = FakeSettings()
        settings.state.update { it.copy(defaultPlayer = DefaultPlayer.LAST_USED, selectedPlayerId = null) }
        players2.players = emptyList()
        val none = PlayerViewModel(players2, FakeEvents(), settings) { 0L }
        vms += none
        val messages = mutableListOf<PlayerMessage>()
        val job = launch { none.messages.collect { messages += it } }
        none.enqueueTracks(listOf(1, 2), Placement.PLAY_NOW)
        assertEquals(listOf(PlayerMessage.NoPlayer), messages)
        assertTrue(players2.commands.isEmpty())
        job.cancel()
    }

    @Test
    fun aRefusalIsSaidAndNothingElseIsSent() = vmTest {
        val (vm, players) = setup()
        val messages = mutableListOf<PlayerMessage>()
        val job = launch { vm.messages.collect { messages += it } }
        players.commandResult = ApiResult.Err(AppError.Forbidden("no"))
        vm.enqueueTracks(listOf(31, 32, 33, 34), Placement.ADD_TO_QUEUE)
        // One command for the whole list: refused, so none of it went on.
        assertEquals(listOf("tracks [31, 32, 33, 34] ADD_TO_QUEUE $me"), players.commands.filter { it.startsWith("tracks") })
        assertTrue(players.commands.none { it.startsWith("enqueue") || it.startsWith("load") })
        assertEquals(PlayerMessage.Failed(AppError.Forbidden("no")), messages.last())
        job.cancel()
    }
}
