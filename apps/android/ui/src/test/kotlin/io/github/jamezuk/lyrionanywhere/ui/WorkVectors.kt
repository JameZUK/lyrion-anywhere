package io.github.jamezuk.lyrionanywhere.ui

import io.github.jamezuk.lyrionanywhere.core.Track
import io.github.jamezuk.lyrionanywhere.core.TrackGroup
import io.github.jamezuk.lyrionanywhere.core.WorkCredits
import io.github.jamezuk.lyrionanywhere.data.WorkRules
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * A Kotlin double of the shared works rules (`mobile/src/works.rs`: `work_groups` and
 * `work_credits`), for tests that can't load the Rust library. It is held to the same shared
 * vectors as the Rust and web code ([WorkVectors], `WorkRulesVectorsTest`), so it can't drift
 * from the rule the app really runs.
 */
object KotlinWorkRules : WorkRules {
    /** Text that says something, trimmed; or nothing (Rust's `said`). */
    private fun said(s: String?): String? = s?.trim()?.takeIf { it.isNotEmpty() }

    /** Text that says something, as given; or nothing (Rust's `present`). */
    private fun present(s: String?): String? = s?.takeIf { it.isNotBlank() }

    private fun same(a: String, b: String) = a.trim().lowercase() == b.trim().lowercase()

    private data class Key(val workId: Long?, val work: String?, val grouping: String?, val performance: String?)

    private fun key(t: Track): Key {
        val work = said(t.work)
        // An id without a title is no work to show.
        return Key(if (work != null) t.workId else null, work, said(t.grouping), said(t.performance))
    }

    override fun groups(tracks: List<Track>): List<TrackGroup> {
        val out = mutableListOf<TrackGroup>()
        var headed = false
        var i = 0
        while (i < tracks.size) {
            val k = key(tracks[i])
            var end = i + 1
            while (end < tracks.size && key(tracks[end]) == k) end++
            val hasHeading = k.work != null || k.grouping != null
            headed = headed || hasHeading
            out += TrackGroup(
                work = k.work,
                workId = k.workId,
                grouping = k.grouping,
                composer = if (hasHeading) present(tracks[i].composer) else null,
                performance = if (hasHeading) k.performance else null,
                start = i.toUInt(),
                count = (end - i).toUInt(),
            )
            i = end
        }
        return if (headed) out else emptyList()
    }

    override fun credits(track: Track): WorkCredits? {
        val work = present(track.work) ?: return null
        val composer = present(track.composer)
        val performers = mutableListOf<String>()
        for (raw in listOfNotNull(track.trackArtist, track.band, track.conductor, track.albumArtist)) {
            val name = raw.trim()
            if (name.isEmpty() || (composer != null && same(composer, name)) || performers.any { same(it, name) }) continue
            performers += name
        }
        return WorkCredits(work.trim(), track.workId, composer?.trim(), performers)
    }
}

/**
 * The shared works vectors (`core/tests/fixtures/work-groups-vectors.json`), which the Rust
 * crate and the web app also pass. Needs Android's `org.json` (run under Robolectric).
 */
object WorkVectors {
    private val all: JSONObject by lazy { JSONObject(File("../../../core/tests/fixtures/work-groups-vectors.json").readText()) }

    data class GroupCase(val name: String, val tracks: List<Track>, val want: List<TrackGroup>)

    data class CreditsCase(val name: String, val track: Track, val want: WorkCredits?)

    val groups: List<GroupCase>
        get() = all.getJSONArray("groups").objects().map { c ->
            GroupCase(c.getString("name"), c.getJSONArray("tracks").objects().map(::track), c.getJSONArray("want").objects().map(::group))
        }

    val credits: List<CreditsCase>
        get() = all.getJSONArray("credits").objects().map { c ->
            CreditsCase(c.getString("name"), track(c.getJSONObject("track")), c.optJSONObject("want")?.let(::credits))
        }

    private fun JSONArray.objects(): List<JSONObject> = (0 until length()).map { getJSONObject(it) }

    /** LMS's text as the Rust parser reads it: control characters dropped, blank is none, a number is its digits. */
    private fun text(o: JSONObject, k: String): String? = when (val v = o.opt(k)) {
        is String -> v.filter { !it.isISOControl() }.takeIf { it.isNotBlank() }
        is Number -> v.toString()
        else -> null
    }

    /** An id as the Rust parser reads it: a positive number, or a string of one. */
    private fun id(o: JSONObject, k: String): Long? = when (val v = o.opt(k)) {
        is Number -> v.toLong()
        is String -> v.split(',').first().trim().toLongOrNull()
        else -> null
    }?.takeIf { it > 0 && it < 1_000_000_000_000_000_000 }

    /** A track as LMS answers it (tags b, h, 1 and A), the fields the rules read. */
    fun track(o: JSONObject): Track = Track(
        id = id(o, "id"),
        title = text(o, "title").orEmpty(),
        artist = text(o, "artist"),
        album = null,
        albumId = null,
        artistId = null,
        durationSecs = null,
        trackNumber = null,
        artwork = null,
        queueIndex = null,
        discNumber = null,
        discCount = null,
        genre = null,
        format = null,
        year = null,
        work = text(o, "work"),
        workId = id(o, "work_id"),
        grouping = text(o, "grouping"),
        performance = text(o, "performance"),
        composer = text(o, "composer"),
        conductor = text(o, "conductor"),
        band = text(o, "band"),
        trackArtist = text(o, "trackartist"),
        albumArtist = text(o, "albumartist"),
    )

    private fun str(o: JSONObject, k: String): String? = if (o.isNull(k)) null else o.getString(k)

    private fun group(o: JSONObject) = TrackGroup(
        work = str(o, "work"),
        workId = if (o.isNull("work_id")) null else o.getLong("work_id"),
        grouping = str(o, "grouping"),
        composer = str(o, "composer"),
        performance = str(o, "performance"),
        start = o.getInt("start").toUInt(),
        count = o.getInt("count").toUInt(),
    )

    private fun credits(o: JSONObject) = WorkCredits(
        work = o.getString("work"),
        workId = if (o.isNull("work_id")) null else o.getLong("work_id"),
        composer = str(o, "composer"),
        performers = o.getJSONArray("performers").let { a -> (0 until a.length()).map { a.getString(it) } },
    )
}

/** A track of a work, for screens and view models. */
fun workTrack(
    id: Long,
    title: String,
    work: String? = null,
    workId: Long? = null,
    grouping: String? = null,
    performance: String? = null,
    composer: String? = null,
    disc: Int? = null,
    trackArtist: String? = null,
    band: String? = null,
    conductor: String? = null,
    albumArtist: String? = null,
    artist: String? = "Artist",
) = sampleTrack(id, disc = disc, artist = artist ?: "").copy(
    title = title,
    artist = artist,
    trackNumber = id.toUInt(),
    work = work,
    workId = workId,
    grouping = grouping,
    performance = performance,
    composer = composer,
    trackArtist = trackArtist,
    band = band,
    conductor = conductor,
    albumArtist = albumArtist,
)
