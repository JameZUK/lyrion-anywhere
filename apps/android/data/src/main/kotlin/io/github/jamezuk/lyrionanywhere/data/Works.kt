package io.github.jamezuk.lyrionanywhere.data

import io.github.jamezuk.lyrionanywhere.core.Track
import io.github.jamezuk.lyrionanywhere.core.TrackGroup
import io.github.jamezuk.lyrionanywhere.core.WorkCredits
import io.github.jamezuk.lyrionanywhere.core.workCredits
import io.github.jamezuk.lyrionanywhere.core.workGroups

/**
 * Classical works (issue #56): how an album's tracks fall into groups, and what Now playing
 * shows for a track of a work. The rules are the Rust core's (`mobile/src/works.rs`), shared
 * with the web app and held to `core/tests/fixtures/work-groups-vectors.json`. A seam: the
 * screens' and view models' tests use a Kotlin double checked against the same vectors.
 */
interface WorkRules {
    /**
     * The groups of an album's [tracks] (in LMS's order). Empty: the album has no works or
     * groupings, and is shown exactly as before.
     */
    fun groups(tracks: List<Track>): List<TrackGroup>

    /** What Now playing shows for [track]; null when it is not a track of a work. */
    fun credits(track: Track): WorkCredits?
}

/** The Rust core's rules. Never throws: a failure is "no groups" or "not a work". */
object RustWorkRules : WorkRules {
    override fun groups(tracks: List<Track>): List<TrackGroup> =
        if (tracks.isEmpty()) emptyList() else runCatching { workGroups(tracks) }.getOrDefault(emptyList())

    override fun credits(track: Track): WorkCredits? =
        if (track.work.isNullOrBlank()) null else runCatching { workCredits(track) }.getOrNull()
}

/**
 * The groups that can be drawn over [size] tracks: each within the list, in order, without
 * gaps or overlaps. Anything else (which the shared rule never gives) means no groups, so a
 * confused answer shows the album plainly rather than a wrong heading over the wrong tracks.
 */
fun drawableGroups(groups: List<TrackGroup>, size: Int): List<TrackGroup> {
    if (groups.isEmpty()) return groups
    var at = 0L
    for (g in groups) {
        val start = g.start.toLong()
        val count = g.count.toLong()
        if (start != at || count <= 0 || start + count > size) return emptyList()
        at = start + count
    }
    return if (at == size.toLong()) groups else emptyList()
}

/** Whether [group] has a heading (a work, or a grouping): otherwise it is a plain run. */
val TrackGroup.headed: Boolean get() = !work.isNullOrBlank() || !grouping.isNullOrBlank()

/** A heading's title: the work, or else the grouping. */
val TrackGroup.heading: String? get() = work?.takeIf { it.isNotBlank() } ?: grouping?.takeIf { it.isNotBlank() }

/** The grouping shown beneath the work's title, when the group has both. */
val TrackGroup.subheading: String? get() = grouping?.takeIf { it.isNotBlank() && !work.isNullOrBlank() }

/**
 * The library track ids to play for [group] of [tracks], in order (tracks without an id are
 * left out). Empty when the group doesn't fit the list.
 */
fun groupTrackIds(tracks: List<Track>, group: TrackGroup): List<Long> {
    val start = group.start.toLong()
    val end = start + group.count.toLong()
    if (start < 0 || end > tracks.size || start >= end) return emptyList()
    return tracks.subList(start.toInt(), end.toInt()).mapNotNull { it.id?.takeIf { id -> id > 0 } }
}
