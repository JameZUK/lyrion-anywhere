package io.github.jamezuk.lyrionanywhere.ui.library

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import io.github.jamezuk.lyrionanywhere.core.LibraryFilter
import io.github.jamezuk.lyrionanywhere.core.Placement
import io.github.jamezuk.lyrionanywhere.core.Recording
import io.github.jamezuk.lyrionanywhere.core.Work
import io.github.jamezuk.lyrionanywhere.data.ApiResult
import io.github.jamezuk.lyrionanywhere.data.AppError
import io.github.jamezuk.lyrionanywhere.data.LibraryRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch

// Classical works (issue #56): LMS's own works (a composer and a title, from the files' WORK
// tags), browsed when the server announces them and the library has some. Nothing here is
// guessed from titles or genres.

/**
 * A repository call that must never bring the screen down: anything it throws (other than
 * being cancelled) is no answer.
 */
private suspend fun <T> safely(block: suspend () -> ApiResult<T>): ApiResult<T>? = try {
    block()
} catch (e: CancellationException) {
    throw e
} catch (e: Exception) {
    null
}

/** Whether works can be browsed now, and for which virtual library (null: the whole library). */
data class WorksAccess(val available: Boolean = false, val libraryId: String? = null) {
    companion object {
        val NONE = WorksAccess()
    }
}

/**
 * Whether to show works at all: true only when the server announces them and the chosen
 * library has some. Asked again when the virtual library changes (hidden meanwhile) and on
 * [refresh]; hidden on any error, and an answer for a library no longer chosen is dropped.
 */
class WorksAvailabilityViewModel(
    private val library: LibraryRepository,
    libraryId: Flow<String?> = flowOf(null),
) : ViewModel() {
    private val _state = MutableStateFlow(WorksAccess.NONE)
    val state: StateFlow<WorksAccess> = _state.asStateFlow()
    private var current: String? = null
    private var job: Job? = null

    init {
        viewModelScope.launch {
            libraryId.distinctUntilChanged().collect {
                current = it
                _state.value = WorksAccess(false, it)
                refresh()
            }
        }
    }

    /** Ask again (the library may have been rescanned). What is shown stays until the answer. */
    fun refresh() {
        val lib = current
        job?.cancel()
        job = viewModelScope.launch {
            val r = safely { library.worksAvailable(lib) }
            val yes = (r as? ApiResult.Ok)?.value == true
            if (lib == current) _state.value = WorksAccess(yes, lib)
        }
    }
}

/** All works, in LMS's order (composer, then title), with a search box (after a short pause). */
@OptIn(FlowPreview::class)
class WorksViewModel(
    private val library: LibraryRepository,
    libraryId: Flow<String?> = flowOf(null),
) : PagedViewModel<Work>() {
    private val _query = MutableStateFlow("")
    val query: StateFlow<String> = _query.asStateFlow()
    private var currentLibrary: String? = null

    init {
        viewModelScope.launch {
            libraryId.distinctUntilChanged().collect {
                currentLibrary = it
                restart()
            }
        }
        viewModelScope.launch {
            _query.map { it.trim() }.distinctUntilChanged().drop(1).debounce(SearchViewModel.DEBOUNCE_MS).collect { restart() }
        }
    }

    fun onQueryChange(q: String) {
        _query.value = q.take(200)
    }

    override fun keyOf(item: Work): Any = item.id

    override suspend fun page(start: Int, count: Int) =
        library.works(start, count, _query.value.trim().ifEmpty { null }, LibraryFilter(libraryId = currentLibrary))
            .page({ it.items }, { it.total })
}

/** One row of the works list: a composer's heading, or a work. */
sealed interface WorksRow {
    val key: String

    /** A composer's heading ([name] blank: the works whose composer LMS doesn't know). */
    data class Composer(val name: String, val at: Int) : WorksRow {
        override val key: String get() = "composer-$at"
    }

    data class Item(val work: Work, val at: Int) : WorksRow {
        override val key: String get() = "work-${work.id}-$at"
    }
}

/** The works list as drawn: each composer's heading before their first work (in LMS's order). */
fun worksRows(works: List<Work>): List<WorksRow> {
    val out = ArrayList<WorksRow>(works.size + works.size / 4 + 1)
    var previous: String? = null
    works.forEachIndexed { i, w ->
        val composer = w.composer?.trim().orEmpty()
        if (i == 0 || !composer.equals(previous, ignoreCase = true)) out += WorksRow.Composer(composer, i)
        previous = composer
        out += WorksRow.Item(w, i)
    }
    return out
}

/** A work's page: the work (null when the library doesn't have it) and its recordings. */
data class WorkDetail(val work: Work?, val recordings: List<Recording>)

/** What a work's page has to say (a snackbar). */
sealed interface WorkMessage {
    data class Failed(val error: AppError) : WorkMessage

    /** The recording has no tracks that can be played. */
    data object NothingToPlay : WorkMessage
}

/**
 * A work's page: the work and its recordings. A recording's Play, Play next and Add to queue
 * play exactly its tracks (the work's tracks on that album, of that performance), by id, in
 * order, through [play] (the player's `enqueueTracks`).
 */
class WorkViewModel(
    private val library: LibraryRepository,
    private val workId: Long,
    private val libraryId: String?,
    private val play: (List<Long>, Placement) -> Unit,
) : ViewModel() {
    private val _state = MutableStateFlow<Loadable<WorkDetail>>(Loadable.Loading)
    val state: StateFlow<Loadable<WorkDetail>> = _state.asStateFlow()
    private val _messages = Channel<WorkMessage>(Channel.BUFFERED)
    val messages: Flow<WorkMessage> = _messages.receiveAsFlow()

    init {
        load()
    }

    fun load() {
        _state.value = Loadable.Loading
        viewModelScope.launch {
            val work = async { library.work(workId) }
            val recordings = async { library.workRecordings(workId, libraryId) }
            val w = work.await()
            val r = recordings.await()
            _state.value = when {
                w is ApiResult.Err -> Loadable.Failed(w.error)
                r is ApiResult.Err -> Loadable.Failed(r.error)
                else -> Loadable.Ready(WorkDetail((w as ApiResult.Ok).value, (r as ApiResult.Ok).value))
            }
        }
    }

    /** Play [recording] now, next or at the end of the queue: exactly its tracks, in order. */
    fun playRecording(recording: Recording, placement: Placement) {
        viewModelScope.launch {
            when (val r = library.recordingTracks(workId, recording.albumId, recording.performance)) {
                is ApiResult.Err -> _messages.trySend(WorkMessage.Failed(r.error))
                is ApiResult.Ok -> {
                    val ids = r.value.mapNotNull { t -> t.id?.takeIf { it > 0 } }
                    if (ids.isEmpty()) _messages.trySend(WorkMessage.NothingToPlay) else play(ids, placement)
                }
            }
        }
    }
}

/**
 * A composer's works, for their artist page (a *Works* section). Read only while works can
 * be browsed; nothing on any error (the section is left out).
 */
class ComposerWorksViewModel(
    private val library: LibraryRepository,
    private val artistId: Long,
    access: Flow<WorksAccess> = flowOf(WorksAccess.NONE),
) : ViewModel() {
    private val _works = MutableStateFlow<List<Work>>(emptyList())
    val works: StateFlow<List<Work>> = _works.asStateFlow()

    init {
        viewModelScope.launch {
            access.distinctUntilChanged().collect { a ->
                _works.value = if (!a.available) {
                    emptyList()
                } else {
                    (safely { library.composerWorks(artistId, a.libraryId) } as? ApiResult.Ok)?.value.orEmpty()
                }
            }
        }
    }
}
