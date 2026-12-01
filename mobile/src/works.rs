//! Classical works (issue #56).
//!
//! LMS 9 keeps *works*: a composer and a title, read from the files' WORK tags (by default
//! only for tracks in its "classical genres"). A track may also carry a GROUPING (tracks
//! that belong together without being a work) and a PERFORMANCE (to tell two performances
//! of one work on the same album apart). Everything here is LMS's own model: nothing is
//! guessed from titles or genres.
//!
//! This module parses LMS's answers (never trusting their shape), says how an album's
//! tracks fall into groups, and says what Now playing shows for a track of a work. The web
//! app has the same rules (`web/app/src/lib/lms/works.ts`); both are tested against
//! `core/tests/fixtures/work-groups-vectors.json`.

use serde_json::Value;

use crate::art::cover_key;
use crate::model::{Track, clean_text, int_of, loop_of, positive_id, text_of, total_of};

/// A work, as LMS has it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Work {
    pub id: i64,
    pub title: String,
    pub composer: Option<String>,
    pub composer_id: Option<i64>,
    /// How many albums hold it. (Its recordings may be more: an album can hold two
    /// performances.)
    pub album_count: u32,
    /// Artwork key for [`crate::Art::fetch`]: the cover of one of its recordings.
    pub artwork: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorkPage {
    pub total: u32,
    pub items: Vec<Work>,
}

/// Someone performing on a recording. Without an id (LMS's names and ids didn't line up)
/// the name is shown but can't be followed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Performer {
    pub name: String,
    pub artist_id: Option<i64>,
}

/// One recording of a work: an album, and one performance on it when the album holds
/// several.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Recording {
    pub album_id: i64,
    pub album: String,
    pub year: Option<i32>,
    /// The tracks' PERFORMANCE tag; `None` when they carry none.
    pub performance: Option<String>,
    /// The work's artists, orchestra and conductor on this album, as LMS lists them.
    pub performers: Vec<Performer>,
    pub artwork: Option<String>,
}

/// A run of an album's tracks: under a heading (a work, or a grouping), or plain.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TrackGroup {
    /// The work's title, when the run is a work (or part of one).
    pub work: Option<String>,
    pub work_id: Option<i64>,
    /// The tracks' grouping. With no work it is the heading; with one it goes beneath it.
    pub grouping: Option<String>,
    /// The first track's composer, for the heading.
    pub composer: Option<String>,
    pub performance: Option<String>,
    /// Where the run starts in the list that was given, and how many tracks it has.
    pub start: u32,
    pub count: u32,
}

/// What Now playing shows for a track of a work.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorkCredits {
    pub work: String,
    pub work_id: Option<i64>,
    pub composer: Option<String>,
    /// Soloist or artist, orchestra, conductor: each name once, never the composer.
    pub performers: Vec<String>,
}

/// Most albums a work is counted on (the answer is LMS's; this only bounds the work done).
const MAX_ALBUMS_COUNTED: usize = 10_000;
/// Most performers kept for one recording.
const MAX_PERFORMERS: usize = 20;
/// Most characters of LMS's performer list that are looked at.
const MAX_LIST_CHARS: usize = 8192;

fn work_from(w: &Value) -> Option<Work> {
    Some(Work {
        id: positive_id(&w["work_id"])?,
        title: text_of(&w["work"]).filter(|t| !t.trim().is_empty())?,
        composer: text_of(&w["composer"]),
        composer_id: positive_id(&w["composer_id"]),
        album_count: album_count(&w["album_id"]),
        artwork: w.get("artwork_track_id").and_then(cover_key),
    })
}

/// How many albums LMS's `album_id` names: a comma list (`"2,3"`), or one number.
fn album_count(v: &Value) -> u32 {
    match v {
        Value::Number(_) => u32::from(positive_id(v).is_some()),
        Value::String(s) => {
            let mut seen = std::collections::HashSet::new();
            s.split(',')
                .take(MAX_ALBUMS_COUNTED)
                .filter_map(|p| p.trim().parse::<i64>().ok())
                .filter(|i| *i > 0 && seen.insert(*i))
                .count() as u32
        }
        _ => 0,
    }
}

/// A page of works (`works_loop`); rows without an id or a title are left out.
pub(crate) fn works_from(v: &Value) -> WorkPage {
    let items: Vec<Work> = loop_of(v, "works_loop").filter_map(work_from).collect();
    WorkPage {
        total: total_of(v, items.len()),
        items,
    }
}

/// How many works LMS says there are (`count`); nothing usable counts as none.
pub(crate) fn works_count(v: &Value) -> u32 {
    int_of(&v["count"])
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0)
}

/// LMS's comma lists of names and ids, paired. A name with a comma in it breaks the list
/// apart; when the two lists then differ in length the names are kept whole, without ids.
fn performers_from(names: &Value, ids: &Value) -> Vec<Performer> {
    let raw = match names {
        Value::String(s) => s.as_str(),
        _ => return Vec::new(),
    };
    // Bounded before it is split: LMS's own list is a handful of names.
    let cut = raw
        .char_indices()
        .nth(MAX_LIST_CHARS)
        .map_or(raw.len(), |(i, _)| i);
    let split: Vec<String> = raw[..cut]
        .split(',')
        .map(|n| clean_text(n).trim().to_owned())
        .filter(|n| !n.is_empty())
        .collect();
    let ids: Vec<Option<i64>> = match ids {
        Value::String(s) => s
            .split(',')
            .take(MAX_LIST_CHARS)
            .map(|p| p.trim().parse::<i64>().ok().filter(|i| *i > 0))
            .collect(),
        Value::Number(_) => vec![positive_id(ids)],
        _ => Vec::new(),
    };
    if split.is_empty() {
        return Vec::new();
    }
    if cut == raw.len() && split.len() == ids.len() {
        let mut out: Vec<Performer> = Vec::new();
        for (name, id) in split.into_iter().zip(ids) {
            if out.len() == MAX_PERFORMERS {
                break;
            }
            if !out.iter().any(|p| same_name(&p.name, &name)) {
                out.push(Performer {
                    name,
                    artist_id: id,
                });
            }
        }
        out
    } else {
        vec![Performer {
            name: clean_text(&split.join(", ")),
            artist_id: None,
        }]
    }
}

/// The recordings of a work (`albums … work_id:`): a row per album and performance.
pub(crate) fn recordings_from(v: &Value) -> Vec<Recording> {
    loop_of(v, "albums_loop")
        .filter_map(|a| {
            Some(Recording {
                album_id: positive_id(&a["id"]).or_else(|| positive_id(&a["album_id"]))?,
                album: text_of(&a["album"]).unwrap_or_default(),
                year: int_of(&a["year"])
                    .filter(|y| *y > 0 && *y < 10_000)
                    .map(|y| y as i32),
                performance: present(text_of(&a["performance"])),
                performers: performers_from(&a["artists"], &a["artist_ids"]),
                artwork: a.get("artwork_track_id").and_then(cover_key),
            })
        })
        .collect()
}

/// Text that says something, or nothing.
fn present(s: Option<String>) -> Option<String> {
    s.filter(|t| !t.trim().is_empty())
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Do two performances match? No tag and an empty one are the same.
pub(crate) fn same_performance(a: Option<&str>, b: Option<&str>) -> bool {
    a.map(str::trim).filter(|s| !s.is_empty()) == b.map(str::trim).filter(|s| !s.is_empty())
}

/// Text that says something, trimmed; or nothing.
fn said(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// What a run of tracks has in common: its work (id and title), grouping and performance.
fn group_key(t: &Track) -> (Option<i64>, Option<&str>, Option<&str>, Option<&str>) {
    let work = said(&t.work);
    // An id without a title is no work to show.
    (
        work.and(t.work_id),
        work,
        said(&t.grouping),
        said(&t.performance),
    )
}

/// How an album's tracks (in LMS's order) fall into groups: each maximal run of
/// consecutive tracks with the same work, grouping and performance. A run with a work or a
/// grouping gets a heading; other runs are plain. An album where no track has either has
/// no groups at all (and is shown as it always was). The order is never changed, so the
/// same work coming back later is another group.
#[uniffi::export]
pub fn work_groups(tracks: Vec<Track>) -> Vec<TrackGroup> {
    let mut out: Vec<TrackGroup> = Vec::new();
    let mut headed = false;
    let mut i = 0;
    while i < tracks.len() {
        let key = group_key(&tracks[i]);
        let mut end = i + 1;
        while end < tracks.len() && group_key(&tracks[end]) == key {
            end += 1;
        }
        let (work_id, work, grouping, performance) = key;
        let has_heading = work.is_some() || grouping.is_some();
        headed |= has_heading;
        out.push(TrackGroup {
            work: work.map(str::to_owned),
            work_id,
            grouping: grouping.map(str::to_owned),
            composer: if has_heading {
                present(tracks[i].composer.clone())
            } else {
                None
            },
            performance: if has_heading {
                performance.map(str::to_owned)
            } else {
                None
            },
            start: i as u32,
            count: (end - i) as u32,
        });
        i = end;
    }
    if headed { out } else { Vec::new() }
}

/// What Now playing shows for a track of a work: the work, its composer, and who plays
/// it. The performers are the track artist, the orchestra, the conductor and the album
/// artist, in that order, each once and never the composer. (LMS's plain `artist` is not
/// used: for a work it can be the composer.) `None` for a track of no work.
#[uniffi::export]
pub fn work_credits(track: Track) -> Option<WorkCredits> {
    let work = present(track.work.clone())?;
    let composer = present(track.composer.clone());
    let mut performers: Vec<String> = Vec::new();
    for name in [
        &track.track_artist,
        &track.band,
        &track.conductor,
        &track.album_artist,
    ]
    .into_iter()
    .flatten()
    {
        let name = name.trim();
        if name.is_empty()
            || composer.as_deref().is_some_and(|c| same_name(c, name))
            || performers.iter().any(|p| same_name(p, name))
        {
            continue;
        }
        performers.push(name.to_owned());
    }
    Some(WorkCredits {
        work: work.trim().to_owned(),
        work_id: track.work_id,
        composer: composer.map(|c| c.trim().to_owned()),
        performers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::track_from;
    use serde_json::json;

    fn vectors() -> Value {
        serde_json::from_str(include_str!(
            "../../core/tests/fixtures/work-groups-vectors.json"
        ))
        .unwrap()
    }

    fn tracks(v: &Value) -> Vec<Track> {
        v.as_array().unwrap().iter().map(track_from).collect()
    }

    #[test]
    fn groups_match_the_shared_vectors() {
        let v = vectors();
        let cases = v["groups"].as_array().unwrap();
        assert!(cases.len() >= 7);
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let got: Vec<Value> = work_groups(tracks(&case["tracks"]))
                .into_iter()
                .map(|g| {
                    json!({
                        "work": g.work, "work_id": g.work_id, "grouping": g.grouping,
                        "composer": g.composer, "performance": g.performance,
                        "start": g.start, "count": g.count,
                    })
                })
                .collect();
            assert_eq!(Value::from(got), case["want"], "{name}");
        }
    }

    #[test]
    fn credits_match_the_shared_vectors() {
        let v = vectors();
        let cases = v["credits"].as_array().unwrap();
        assert!(cases.len() >= 5);
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let got = work_credits(track_from(&case["track"])).map(|c| {
                json!({
                    "work": c.work, "work_id": c.work_id, "composer": c.composer,
                    "performers": c.performers,
                })
            });
            assert_eq!(got.unwrap_or(Value::Null), case["want"], "{name}");
        }
    }

    #[test]
    fn groups_cover_every_track_once_and_in_order() {
        // Whatever the tags, the groups (when there are any) tile the list exactly.
        let mut seed = 0x5eed_u64;
        let mut next = move |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for _ in 0..500 {
            let n = next(40) as usize;
            let list: Vec<Track> = (0..n)
                .map(|i| {
                    let mut t = json!({"id": i + 1, "title": "T"});
                    if next(3) > 0 {
                        t["work"] = json!(format!("Work {}", next(3)));
                        t["work_id"] = json!(next(3) + 1);
                    }
                    if next(4) == 0 {
                        t["grouping"] = json!(format!("G{}", next(2)));
                    }
                    if next(5) == 0 {
                        t["performance"] = json!(format!("P{}", next(2)));
                    }
                    track_from(&t)
                })
                .collect();
            let any = list
                .iter()
                .any(|t| t.work.is_some() || t.grouping.is_some());
            let groups = work_groups(list.clone());
            assert_eq!(groups.is_empty(), !any);
            let mut at = 0;
            for g in &groups {
                assert_eq!(g.start, at, "no gap and no overlap");
                assert!(g.count > 0);
                at += g.count;
            }
            if any {
                assert_eq!(at as usize, n);
            }
            // Neighbouring groups differ (each run is maximal).
            for pair in groups.windows(2) {
                let key = |g: &TrackGroup| {
                    (
                        g.work_id,
                        g.work.clone(),
                        g.grouping.clone(),
                        list[g.start as usize].performance.clone(),
                    )
                };
                assert_ne!(key(&pair[0]), key(&pair[1]));
            }
        }
    }

    #[test]
    fn works_are_parsed_whatever_shape_the_ids_come_in() {
        // As LMS 9.1.1 answered: `composer_id` a number in one query and a string in another.
        let page = works_from(&json!({
            "count": 3,
            "works_loop": [
                {"work_id": 2, "work": "Symphony No. 5", "composer": "A Composer", "composer_id": "7",
                 "album_id": "2,3", "textkey": "A", "artwork_track_id": "ab12cd34",
                 "favorites_url": "db:work.title=x"},
                {"work_id": "3", "work": "Symphony No. 7", "composer_id": 7, "album_id": 3},
                {"work_id": 4, "work": "Solo piece"}
            ]
        }));
        assert_eq!(page.total, 3);
        assert_eq!(
            page.items[0],
            Work {
                id: 2,
                title: "Symphony No. 5".into(),
                composer: Some("A Composer".into()),
                composer_id: Some(7),
                album_count: 2,
                artwork: Some("music/ab12cd34/cover".into()),
            }
        );
        assert_eq!((page.items[1].id, page.items[1].album_count), (3, 1));
        assert_eq!(page.items[1].composer, None);
        assert_eq!(page.items[2].album_count, 0);
    }

    #[test]
    fn hostile_works_answers_are_dropped_not_trusted() {
        let page = works_from(&json!({
            "count": "lots",
            "works_loop": [
                {"work_id": -1, "work": "No id"},
                {"work_id": 0, "work": "Zero"},
                {"work_id": 5},
                {"work_id": 6, "work": "   "},
                {"work_id": 7, "work": "Kept\u{0}\u{1b}[2J", "album_id": "1,1,x,-4,2", "artwork_track_id": "../../etc"},
                "not a row", 42, null, [1, 2]
            ]
        }));
        assert_eq!(page.items.len(), 1);
        assert_eq!(
            page.total, 1,
            "an unusable count falls back to what was read"
        );
        let w = &page.items[0];
        assert_eq!(
            w.title, "Kept[2J",
            "control characters never reach the screen"
        );
        assert_eq!(w.album_count, 2, "each album once, and only real ids");
        assert_eq!(
            w.artwork, None,
            "an artwork id is digits or hex, nothing else"
        );
        // Not an object, not a list: nothing.
        for v in [
            json!(null),
            json!("x"),
            json!({"works_loop": "x"}),
            json!([]),
        ] {
            assert!(works_from(&v).items.is_empty());
            assert_eq!(works_count(&v), 0);
        }
        assert_eq!(works_count(&json!({"count": 3})), 3);
        assert_eq!(works_count(&json!({"count": "12"})), 12);
        assert_eq!(works_count(&json!({"count": -1})), 0);
    }

    #[test]
    fn recordings_are_a_row_per_album_and_performance() {
        // As LMS 9.1.1 answered `albums 0 50 work_id:1 tags:lyaaSSj`.
        let got = recordings_from(&json!({
            "count": 3,
            "albums_loop": [
                {"id": 3, "album": "Symphonies Nos. 5 & 7", "year": 1975, "work_id": 2, "performance": "",
                 "artist": "An Orchestra", "artist_id": "9", "artist_ids": "9,8",
                 "artists": "An Orchestra,A Conductor", "artwork_track_id": "0a1b2c3d"},
                {"id": 1, "album": "Two Performances", "year": 2002, "performance": "1955"},
                {"id": 1, "album": "Two Performances", "year": 2002, "performance": "1981"},
                {"album": "No id"}
            ]
        }));
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].album_id, 3);
        assert_eq!(got[0].year, Some(1975));
        assert_eq!(got[0].performance, None);
        assert_eq!(
            got[0].performers,
            vec![
                Performer {
                    name: "An Orchestra".into(),
                    artist_id: Some(9)
                },
                Performer {
                    name: "A Conductor".into(),
                    artist_id: Some(8)
                },
            ]
        );
        assert_eq!(got[0].artwork.as_deref(), Some("music/0a1b2c3d/cover"));
        assert_eq!(
            (got[1].album_id, got[1].performance.as_deref()),
            (1, Some("1955"))
        );
        assert_eq!(
            (got[2].album_id, got[2].performance.as_deref()),
            (1, Some("1981"))
        );
        assert!(got[1].performers.is_empty());
    }

    #[test]
    fn a_name_with_a_comma_is_kept_whole_and_cannot_be_followed() {
        let p = |names: Value, ids: Value| performers_from(&names, &ids);
        // Two lists that no longer line up: one name, no id.
        assert_eq!(
            p(json!("Composer, A,An Orchestra"), json!("9,8")),
            vec![Performer {
                name: "Composer, A, An Orchestra".into(),
                artist_id: None
            }]
        );
        // The same person twice is listed once.
        assert_eq!(p(json!("A Pianist,a pianist"), json!("4,4")).len(), 1);
        // Ids that are not ids give a name that can't be followed.
        assert_eq!(
            p(json!("A,B"), json!("x,-2")),
            vec![
                Performer {
                    name: "A".into(),
                    artist_id: None
                },
                Performer {
                    name: "B".into(),
                    artist_id: None
                },
            ]
        );
        assert!(p(json!(null), json!("1")).is_empty());
        assert!(p(json!(" , ,"), json!("1,2,3")).is_empty());
        assert!(p(json!({"a": 1}), json!([1])).is_empty());
        // A flood of names is bounded.
        let many = (0..500)
            .map(|i| format!("N{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let ids = (1..=500)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(p(json!(many), json!(ids)).len(), MAX_PERFORMERS);
        // A list too long to be LMS's is cut, and shown as one bounded line.
        let huge = "Name,".repeat(100_000);
        let got = p(json!(huge), json!("1,".repeat(100_000)));
        assert_eq!(got.len(), 1);
        assert!(got[0].name.chars().count() <= 1024 && got[0].artist_id.is_none());
        // A number is no list of names.
        assert!(p(json!(7), json!(7)).is_empty());
    }

    #[test]
    fn performances_match_when_both_say_the_same_or_nothing() {
        assert!(same_performance(None, None));
        assert!(same_performance(None, Some("")));
        assert!(same_performance(Some(" "), None));
        assert!(same_performance(Some("1955"), Some("1955")));
        assert!(!same_performance(Some("1955"), Some("1981")));
        assert!(!same_performance(Some("1955"), None));
    }
}
