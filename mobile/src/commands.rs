//! LMS command builders, limited to what the gateway's allow-list accepts. They build the
//! same shapes as the web app (`web/app/src/lib/lms/commands.ts`); an integration test runs
//! every one through the real gateway's policy. Ids and text are checked here, so bad
//! input never leaves the device.

use serde_json::{Value, json};

use crate::error::ApiError;

/// The player's status. `b`, `h` and `1` add the current track's work, grouping and
/// performance (classical works, [`crate::works`]); `A` already gave its credits by role.
pub const STATUS_TAGS: &str = "tags:aAlcdeJKjNoqrsTIyxbh1";
pub const QUEUE_TAGS: &str = "tags:alcdJKj";
/// The queue as the app lists it: as [`QUEUE_TAGS`], plus album ids, track and disc numbers
/// (for the gapless markers between tracks that follow on from each other), and each
/// track's work (`b`).
pub const QUEUE_LIST_TAGS: &str = "tags:alcdJKjetib";
/// Albums: artist, album, artwork, year, artist id, and the compilation flag.
pub const ALBUM_TAGS: &str = "tags:aljySw";
/// Tracks: as the web app's, plus album and artist ids, genre, disc, format, sample size
/// and rate, and year (for the album page's details and multi-disc sections).
pub const TRACK_TAGS: &str = "tags:adtlcJKjegiqosITy";
/// An album's tracks: as [`TRACK_TAGS`], plus what groups them (work `b`, grouping `h`,
/// performance `1`) and the credits by role (`A`), for a group's heading.
pub const ALBUM_TRACK_TAGS: &str = "tags:adtlcJKjegiqosITyAbh1";
/// The recordings of a work: album, year, the work's performers by name (`aa`) and id
/// (`SS`), and artwork.
pub const RECORDING_TAGS: &str = "tags:lyaaSSj";

/// Largest page the gateway accepts.
pub const MAX_PAGE: u32 = 500;

pub type Command = Vec<Value>;

/// LMS library ids are positive integers (at most 15 digits, like the web app).
pub fn id(v: i64) -> Result<i64, ApiError> {
    if v > 0 && v < 1_000_000_000_000_000 {
        Ok(v)
    } else {
        Err(ApiError::invalid("bad id"))
    }
}

/// LMS player ids look like MAC addresses.
pub fn is_player_id(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 17
        && b.iter().enumerate().all(|(i, c)| {
            if i % 3 == 2 {
                *c == b':'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

pub fn player_id(v: &str) -> Result<String, ApiError> {
    if is_player_id(v) {
        Ok(v.to_ascii_lowercase())
    } else {
        Err(ApiError::invalid("bad player id"))
    }
}

fn count(n: u32) -> u32 {
    n.clamp(1, MAX_PAGE)
}

/// Text parameters: control characters become spaces, trimmed, at most 200 characters
/// (the gateway allows 256 per argument).
pub fn text(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    t.trim().chars().take(200).collect()
}

/// A year as LMS lists them: 0 ("no year") up to four digits.
pub fn year(v: u32) -> Result<u32, ApiError> {
    if v <= 9999 {
        Ok(v)
    } else {
        Err(ApiError::invalid("bad year"))
    }
}

/// An LMS virtual library id: short hex (the gateway refuses anything else).
pub fn library_id(v: &str) -> Result<&str, ApiError> {
    if (1..=32).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(v)
    } else {
        Err(ApiError::invalid("bad library id"))
    }
}

/// LMS favourite and menu item ids, e.g. `f047f379.3`.
pub fn item_id(v: &str) -> Result<&str, ApiError> {
    if (1..=128).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        Ok(v)
    } else {
        Err(ApiError::invalid("bad item id"))
    }
}

/// An app or radio command word, as LMS lists them (`spotty`, `bbcsounds`, …).
pub fn app_command(v: &str) -> Result<&str, ApiError> {
    if (1..=64).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        Ok(v)
    } else {
        Err(ApiError::invalid("bad app"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AlbumSort {
    Title,
    Artist,
    Year,
    Newest,
    Random,
}

impl AlbumSort {
    fn param(self) -> &'static str {
        match self {
            AlbumSort::Title => "sort:album",
            AlbumSort::Artist => "sort:artistalbum",
            AlbumSort::Year => "sort:yearalbum",
            AlbumSort::Newest => "sort:new",
            AlbumSort::Random => "sort:random",
        }
    }
}

/// LMS contributor roles (the gateway passes on only these).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ArtistRole {
    AlbumArtist,
    Artist,
    Composer,
    Conductor,
    Band,
    TrackArtist,
}

impl ArtistRole {
    pub(crate) fn lms(self) -> &'static str {
        match self {
            ArtistRole::AlbumArtist => "ALBUMARTIST",
            ArtistRole::Artist => "ARTIST",
            ArtistRole::Composer => "COMPOSER",
            ArtistRole::Conductor => "CONDUCTOR",
            ArtistRole::Band => "BAND",
            ArtistRole::TrackArtist => "TRACKARTIST",
        }
    }
}

/// What an album or artist list is narrowed to. Every value is checked before use; a
/// value a list doesn't support is left out (as the web app does).
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct LibraryFilter {
    #[uniffi(default = None)]
    pub genre_id: Option<i64>,
    #[uniffi(default = None)]
    pub year: Option<u32>,
    #[uniffi(default = None)]
    pub artist_id: Option<i64>,
    #[uniffi(default = None)]
    pub compilation: Option<bool>,
    #[uniffi(default = None)]
    pub role: Option<ArtistRole>,
    /// An LMS virtual library, or none for the whole library.
    #[uniffi(default = None)]
    pub library_id: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Genre,
    Year,
    Artist,
    Compilation,
    Role,
    Library,
}

/// `key:value` parameters for the filter, in the web app's order, for `allowed` keys only.
fn filter_params(f: &LibraryFilter, allowed: &[Key]) -> Result<Vec<Value>, ApiError> {
    let mut out = Vec::new();
    let has = |k: Key| allowed.contains(&k);
    if let (true, Some(g)) = (has(Key::Genre), f.genre_id) {
        out.push(json!(format!("genre_id:{}", id(g)?)));
    }
    if let (true, Some(y)) = (has(Key::Year), f.year) {
        out.push(json!(format!("year:{}", year(y)?)));
    }
    if let (true, Some(a)) = (has(Key::Artist), f.artist_id) {
        out.push(json!(format!("artist_id:{}", id(a)?)));
    }
    if let (true, Some(c)) = (has(Key::Compilation), f.compilation) {
        out.push(json!(format!("compilation:{}", u8::from(c))));
    }
    if let (true, Some(r)) = (has(Key::Role), f.role) {
        out.push(json!(format!("role_id:{}", r.lms())));
    }
    if let (true, Some(l)) = (has(Key::Library), f.library_id.as_deref()) {
        out.push(json!(format!("library_id:{}", library_id(l)?)));
    }
    Ok(out)
}

fn in_library(library: Option<&str>) -> LibraryFilter {
    LibraryFilter {
        library_id: library.map(str::to_owned),
        ..Default::default()
    }
}

fn search_param(search: Option<&str>) -> Option<Value> {
    search
        .map(text)
        .filter(|s| !s.is_empty())
        .map(|s| json!(format!("search:{s}")))
}

// --- library -----------------------------------------------------------------------------

pub fn players() -> Command {
    vec![json!("players"), json!(0), json!(100)]
}

/// All sync groups (the gateway keeps only players the caller may control).
pub fn sync_groups() -> Command {
    vec![json!("syncgroups"), json!("?")]
}

pub fn albums(
    start: u32,
    n: u32,
    sort: AlbumSort,
    search: Option<&str>,
    filter: &LibraryFilter,
) -> Result<Command, ApiError> {
    let mut c = vec![
        json!("albums"),
        json!(start),
        json!(count(n)),
        json!(ALBUM_TAGS),
        json!(sort.param()),
    ];
    c.extend(search_param(search));
    c.extend(filter_params(
        filter,
        &[
            Key::Genre,
            Key::Year,
            Key::Artist,
            Key::Compilation,
            Key::Role,
            Key::Library,
        ],
    )?);
    Ok(c)
}

/// The ids as a checked, comma-separated list that fits [`ID_LIST_MAX`].
fn id_list(ids: &[i64]) -> Result<String, ApiError> {
    let list = ids
        .iter()
        .map(|v| id(*v).map(|v| v.to_string()))
        .collect::<Result<Vec<_>, _>>()?
        .join(",");
    if list.is_empty() || list.len() > ID_LIST_MAX {
        return Err(ApiError::invalid("bad id list"));
    }
    Ok(list)
}

/// Albums by id (a Home shelf). LMS answers in its own order.
pub fn albums_by_ids(ids: &[i64]) -> Result<Command, ApiError> {
    Ok(vec![
        json!("albums"),
        json!(0),
        json!(ids.len().min(MAX_PAGE as usize)),
        json!(ALBUM_TAGS),
        json!(format!("album_id:{}", id_list(ids)?)),
    ])
}

/// Tracks by id (listening history). LMS answers in its own order.
pub fn tracks_by_ids(ids: &[i64]) -> Result<Command, ApiError> {
    Ok(vec![
        json!("titles"),
        json!(0),
        json!(ids.len().min(MAX_PAGE as usize)),
        json!(TRACK_TAGS),
        json!(format!("track_id:{}", id_list(ids)?)),
    ])
}

pub fn album_by_id(album: i64) -> Result<Command, ApiError> {
    Ok(vec![
        json!("albums"),
        json!(0),
        json!(1),
        json!(ALBUM_TAGS),
        json!(format!("album_id:{}", id(album)?)),
    ])
}

/// An artist's albums, oldest first; with a role, only those where they have that role.
pub fn artist_albums(artist: i64, role: Option<ArtistRole>) -> Result<Command, ApiError> {
    let mut c = vec![
        json!("albums"),
        json!(0),
        json!(MAX_PAGE),
        json!(ALBUM_TAGS),
        json!("sort:yearalbum"),
        json!(format!("artist_id:{}", id(artist)?)),
    ];
    if let Some(r) = role {
        c.push(json!(format!("role_id:{}", r.lms())));
    }
    Ok(c)
}

pub fn artists(
    start: u32,
    n: u32,
    search: Option<&str>,
    filter: &LibraryFilter,
) -> Result<Command, ApiError> {
    let mut c = vec![json!("artists"), json!(start), json!(count(n))];
    c.extend(search_param(search));
    c.extend(filter_params(
        filter,
        &[Key::Genre, Key::Role, Key::Library],
    )?);
    Ok(c)
}

/// Does the library have any artists in this role? (One row is enough to tell.)
pub fn has_role(role: ArtistRole, library: Option<&str>) -> Result<Command, ApiError> {
    let f = LibraryFilter {
        role: Some(role),
        ..in_library(library)
    };
    let mut c = vec![json!("artists"), json!(0), json!(1)];
    c.extend(filter_params(&f, &[Key::Role, Key::Library])?);
    Ok(c)
}

pub fn album_tracks(album: i64) -> Result<Command, ApiError> {
    Ok(vec![
        json!("titles"),
        json!(0),
        json!(MAX_PAGE),
        json!(ALBUM_TRACK_TAGS),
        json!("sort:tracknum"),
        json!(format!("album_id:{}", id(album)?)),
    ])
}

// --- classical works (LMS 9+; see `crate::works`) -------------------------------------------

/// Does the library (or one virtual library) have any works? One row is asked for; LMS's
/// `count` says how many there are.
pub fn works_count(library: Option<&str>) -> Result<Command, ApiError> {
    let mut c = vec![json!("works"), json!(0), json!(1)];
    c.extend(filter_params(&in_library(library), &[Key::Library])?);
    Ok(c)
}

/// A page of works, in LMS's order (composer, then title), optionally matching a search
/// text and narrowed by genre and virtual library.
pub fn works(
    start: u32,
    n: u32,
    search: Option<&str>,
    filter: &LibraryFilter,
) -> Result<Command, ApiError> {
    let mut c = vec![json!("works"), json!(start), json!(count(n))];
    c.extend(search_param(search));
    c.extend(filter_params(filter, &[Key::Genre, Key::Library])?);
    Ok(c)
}

/// A composer's works.
pub fn composer_works(composer: i64, library: Option<&str>) -> Result<Command, ApiError> {
    let mut c = vec![
        json!("works"),
        json!(0),
        json!(MAX_PAGE),
        json!(format!("artist_id:{}", id(composer)?)),
        json!(format!("role_id:{}", ArtistRole::Composer.lms())),
    ];
    c.extend(filter_params(&in_library(library), &[Key::Library])?);
    Ok(c)
}

/// One work by its id.
pub fn work_by_id(work: i64) -> Result<Command, ApiError> {
    Ok(vec![
        json!("works"),
        json!(0),
        json!(1),
        json!(format!("work_id:{}", id(work)?)),
    ])
}

/// The recordings of a work: a row per album and performance.
pub fn work_recordings(work: i64, library: Option<&str>) -> Result<Command, ApiError> {
    let mut c = vec![
        json!("albums"),
        json!(0),
        json!(MAX_PAGE),
        json!(RECORDING_TAGS),
        json!(format!("work_id:{}", id(work)?)),
    ];
    c.extend(filter_params(&in_library(library), &[Key::Library])?);
    Ok(c)
}

/// A work's tracks on one album, in order. (Which performance, when the album holds
/// several, is matched afterwards: the gateway takes no free text here.)
pub fn recording_tracks(work: i64, album: i64) -> Result<Command, ApiError> {
    Ok(vec![
        json!("titles"),
        json!(0),
        json!(MAX_PAGE),
        json!(ALBUM_TRACK_TAGS),
        json!("sort:tracknum"),
        json!(format!("album_id:{}", id(album)?)),
        json!(format!("work_id:{}", id(work)?)),
    ])
}

/// A search term, checked: never empty.
fn search_term(term: &str) -> Result<String, ApiError> {
    let t = text(term);
    if t.is_empty() {
        return Err(ApiError::invalid("enter something to search for"));
    }
    Ok(t)
}

/// LMS's own search: artists, albums and tracks, with how many of each it found
/// (`extended:1` adds the counts and more detail per row).
pub fn search(term: &str, n: u32) -> Result<Command, ApiError> {
    Ok(vec![
        json!("search"),
        json!(0),
        json!(count(n)),
        json!(format!("term:{}", search_term(term)?)),
        json!("extended:1"),
    ])
}

/// A page of tracks matching a search (the Tracks filter of search).
pub fn search_tracks(term: &str, start: u32, n: u32) -> Result<Command, ApiError> {
    Ok(vec![
        json!("titles"),
        json!(start),
        json!(count(n)),
        json!(TRACK_TAGS),
        json!(format!("search:{}", search_term(term)?)),
    ])
}

/// A page of saved playlists matching a search.
pub fn search_playlists(term: &str, start: u32, n: u32) -> Result<Command, ApiError> {
    Ok(vec![
        json!("playlists"),
        json!(start),
        json!(count(n)),
        json!(format!("search:{}", search_term(term)?)),
    ])
}

/// Everyone credited on a track, by role (`tags:AS`: each role's names and ids).
pub fn track_credits(track: i64) -> Result<Command, ApiError> {
    Ok(vec![
        json!("titles"),
        json!(0),
        json!(1),
        json!(format!("track_id:{}", id(track)?)),
        json!("tags:AS"),
    ])
}

/// How many albums an artist has in a role: one row is asked for, and LMS's `count` says
/// how many there are.
pub fn albums_in_role(
    artist: i64,
    role: ArtistRole,
    library: Option<&str>,
) -> Result<Command, ApiError> {
    let mut c = vec![
        json!("albums"),
        json!(0),
        json!(1),
        json!(format!("artist_id:{}", id(artist)?)),
        json!(format!("role_id:{}", role.lms())),
    ];
    c.extend(filter_params(&in_library(library), &[Key::Library])?);
    Ok(c)
}

/// The A–Z index of albums in title order (`tags:Z`: each first character and how many
/// albums start with it), narrowed as the album list is.
pub fn album_index(filter: &LibraryFilter) -> Result<Command, ApiError> {
    let mut c = vec![
        json!("albums"),
        json!(0),
        json!(1),
        json!("tags:Z"),
        json!(AlbumSort::Title.param()),
    ];
    c.extend(filter_params(
        filter,
        &[
            Key::Genre,
            Key::Year,
            Key::Artist,
            Key::Compilation,
            Key::Role,
            Key::Library,
        ],
    )?);
    Ok(c)
}

/// The A–Z index of artists, narrowed as the artist list is.
pub fn artist_index(filter: &LibraryFilter) -> Result<Command, ApiError> {
    let mut c = vec![json!("artists"), json!(0), json!(1), json!("tags:Z")];
    c.extend(filter_params(
        filter,
        &[Key::Genre, Key::Role, Key::Library],
    )?);
    Ok(c)
}

pub fn genres(
    start: u32,
    n: u32,
    library: Option<&str>,
    search: Option<&str>,
) -> Result<Command, ApiError> {
    let mut c = vec![json!("genres"), json!(start), json!(count(n))];
    c.extend(search_param(search));
    c.extend(filter_params(&in_library(library), &[Key::Library])?);
    Ok(c)
}

pub fn genre_by_id(genre: i64) -> Result<Command, ApiError> {
    Ok(vec![
        json!("genres"),
        json!(0),
        json!(1),
        json!(format!("genre_id:{}", id(genre)?)),
    ])
}

pub fn years(start: u32, n: u32, library: Option<&str>) -> Result<Command, ApiError> {
    let mut c = vec![
        json!("years"),
        json!(start),
        json!(count(n)),
        json!("hasAlbums:1"),
    ];
    c.extend(filter_params(&in_library(library), &[Key::Library])?);
    Ok(c)
}

/// One folder of the music folder (the top level without an id). Never a path.
pub fn music_folder(start: u32, n: u32, folder: Option<i64>) -> Result<Command, ApiError> {
    let mut c = vec![json!("musicfolder"), json!(start), json!(count(n))];
    if let Some(f) = folder {
        c.push(json!(format!("folder_id:{}", id(f)?)));
    }
    c.push(json!("tags:cdt"));
    Ok(c)
}

/// LMS's virtual libraries, if any.
pub fn libraries() -> Command {
    vec![json!("libraries")]
}

pub fn favourites(start: u32, n: u32, item: Option<&str>) -> Result<Command, ApiError> {
    let mut c = vec![
        json!("favorites"),
        json!("items"),
        json!(start),
        json!(count(n)),
    ];
    if let Some(i) = item {
        c.push(json!(format!("item_id:{}", item_id(i)?)));
    }
    Ok(c)
}

/// Favourites in SlimBrowse form (`menu:1`), where library items carry their ids.
pub fn favourite_menu(item: Option<&str>) -> Result<Command, ApiError> {
    let mut c = vec![json!("favorites"), json!("items"), json!(0), json!(200)];
    if let Some(i) = item {
        c.push(json!(format!("item_id:{}", item_id(i)?)));
    }
    c.push(json!("menu:1"));
    Ok(c)
}

pub fn playlists(start: u32, n: u32) -> Command {
    vec![json!("playlists"), json!(start), json!(count(n))]
}

pub fn playlist_tracks(playlist: i64) -> Result<Command, ApiError> {
    Ok(vec![
        json!("playlists"),
        json!("tracks"),
        json!(0),
        json!(MAX_PAGE),
        json!(format!("playlist_id:{}", id(playlist)?)),
        json!(TRACK_TAGS),
    ])
}

// --- apps, radio and context menus (SlimBrowse) --------------------------------------------

pub fn apps_list() -> Command {
    vec![json!("apps"), json!(0), json!(100)]
}

pub fn radios_list() -> Command {
    vec![json!("radios"), json!(0), json!(100)]
}

/// The player's home menu, where plugins add entries (filtered by the gateway).
pub fn home_menu() -> Command {
    vec![json!("menu"), json!(0), json!(500), json!("direct:1")]
}

/// What a "More…" (context) menu is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum InfoKind {
    Track,
    Album,
    Artist,
    Genre,
    Playlist,
    Year,
    Folder,
}

impl InfoKind {
    pub(crate) fn command(self) -> &'static str {
        match self {
            InfoKind::Track => "trackinfo",
            InfoKind::Album => "albuminfo",
            InfoKind::Artist => "artistinfo",
            InfoKind::Genre => "genreinfo",
            InfoKind::Playlist => "playlistinfo",
            InfoKind::Year => "yearinfo",
            InfoKind::Folder => "folderinfo",
        }
    }

    /// The selector parameter (`track_id` = 7, `year` = 1999), checked.
    pub(crate) fn selector(self, item: i64) -> Result<(String, String), ApiError> {
        let key = match self {
            InfoKind::Year => {
                let y = u32::try_from(item).map_err(|_| ApiError::invalid("bad year"))?;
                return Ok(("year".into(), year(y)?.to_string()));
            }
            InfoKind::Track => "track_id",
            InfoKind::Album => "album_id",
            InfoKind::Artist => "artist_id",
            InfoKind::Genre => "genre_id",
            InfoKind::Playlist => "playlist_id",
            InfoKind::Folder => "folder_id",
        };
        Ok((key.into(), id(item)?.to_string()))
    }
}

// --- playback (player commands) ----------------------------------------------------------

/// The current track and the one after it (for "Up next").
pub fn status() -> Command {
    vec![json!("status"), json!("-"), json!(2), json!(STATUS_TAGS)]
}

/// Durations and albums of the queue from `from` on (for "sleep at the end of …").
pub fn queue_times(from: u32) -> Command {
    vec![json!("status"), json!(from), json!(500), json!("tags:de")]
}

/// The longest sleep timer the app sets: a day.
pub const MAX_SLEEP_SECS: u32 = 24 * 60 * 60;

/// Stop (and power off) after `seconds`, at most a day; 0 cancels the timer.
pub fn sleep(seconds: u32) -> Command {
    vec![json!("sleep"), json!(seconds.min(MAX_SLEEP_SECS))]
}

pub fn queue(start: u32, n: u32) -> Command {
    vec![
        json!("status"),
        json!(start),
        json!(count(n)),
        json!(QUEUE_TAGS),
    ]
}

/// A page of the queue as the app lists it (see [`QUEUE_LIST_TAGS`]).
pub fn queue_list(start: u32, n: u32) -> Command {
    vec![
        json!("status"),
        json!(start),
        json!(count(n)),
        json!(QUEUE_LIST_TAGS),
    ]
}

pub fn play() -> Command {
    vec![json!("play")]
}

pub fn pause(on: Option<bool>) -> Command {
    match on {
        None => vec![json!("pause")],
        Some(on) => vec![json!("pause"), json!(u8::from(on))],
    }
}

pub fn stop() -> Command {
    vec![json!("stop")]
}

pub fn skip(forward: bool) -> Command {
    vec![
        json!("playlist"),
        json!("index"),
        json!(if forward { "+1" } else { "-1" }),
    ]
}

pub fn jump(index: u32) -> Command {
    vec![json!("playlist"), json!("index"), json!(index)]
}

pub fn seek(seconds: f64) -> Result<Command, ApiError> {
    if !seconds.is_finite() {
        return Err(ApiError::invalid("bad position"));
    }
    let s = (seconds.max(0.0) * 10.0).round() / 10.0;
    Ok(vec![json!("time"), json!(s)])
}

pub fn volume(v: u32) -> Command {
    vec![json!("mixer"), json!("volume"), json!(v.min(100))]
}

/// LMS's per-player "Volume Control" preference: on sets "Output level is fixed at 100%"
/// (`digitalVolumeControl` 0), off gives the volume back (1). LMS wants the value as a string.
pub fn fixed_output_level(on: bool) -> Command {
    vec![
        json!("playerpref"),
        json!("digitalVolumeControl"),
        json!(if on { "0" } else { "1" }),
    ]
}

pub fn mute_toggle() -> Command {
    vec![json!("mixer"), json!("muting"), json!("toggle")]
}

pub fn power(on: bool) -> Command {
    vec![json!("power"), json!(u8::from(on))]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ShuffleMode {
    Off,
    Songs,
    Albums,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RepeatMode {
    Off,
    One,
    All,
}

impl ShuffleMode {
    pub(crate) fn from_lms(v: i64) -> Self {
        match v {
            1 => ShuffleMode::Songs,
            2 => ShuffleMode::Albums,
            _ => ShuffleMode::Off,
        }
    }
}

impl RepeatMode {
    pub(crate) fn from_lms(v: i64) -> Self {
        match v {
            1 => RepeatMode::One,
            2 => RepeatMode::All,
            _ => RepeatMode::Off,
        }
    }
}

pub fn shuffle(mode: ShuffleMode) -> Command {
    let m = match mode {
        ShuffleMode::Off => 0,
        ShuffleMode::Songs => 1,
        ShuffleMode::Albums => 2,
    };
    vec![json!("playlist"), json!("shuffle"), json!(m)]
}

pub fn repeat(mode: RepeatMode) -> Command {
    let m = match mode {
        RepeatMode::Off => 0,
        RepeatMode::One => 1,
        RepeatMode::All => 2,
    };
    vec![json!("playlist"), json!("repeat"), json!(m)]
}

// --- queue editing ------------------------------------------------------------------------

/// Take out the queue entry at `index`.
pub fn remove_from_queue(index: u32) -> Command {
    vec![json!("playlist"), json!("delete"), json!(index)]
}

/// Move the entry at `from` so that it ends up at index `to` (in the new order), as LMS's
/// `playlist move` does.
pub fn move_in_queue(from: u32, to: u32) -> Command {
    vec![json!("playlist"), json!("move"), json!(from), json!(to)]
}

pub fn clear_queue() -> Command {
    vec![json!("playlist"), json!("clear")]
}

// --- synchronisation (player groups) -------------------------------------------------------

/// Sent for the player whose group `other` joins: `<X> sync <Y>` makes Y join X's group
/// (Y's own queue is replaced by the group's).
pub fn sync_with(other: &str) -> Result<Command, ApiError> {
    Ok(vec![json!("sync"), json!(player_id(other)?)])
}

/// Sent for the player that leaves its group (it stops, keeping a copy of the queue).
pub fn unsync() -> Command {
    vec![json!("sync"), json!("-")]
}

/// The gateway's limit on a comma-separated id list (`track_id:1,2,3`).
pub const ID_LIST_MAX: usize = 200;

/// Replace the queue with these library tracks (`play_index` starting there), or append
/// them. Every id is checked, and the list must fit [`ID_LIST_MAX`] (see [`chunk_ids`]).
pub fn load_tracks(ids: &[i64], add: bool, play_index: Option<u32>) -> Result<Command, ApiError> {
    let list = ids
        .iter()
        .map(|v| id(*v).map(|v| v.to_string()))
        .collect::<Result<Vec<_>, _>>()?
        .join(",");
    if list.is_empty() || list.len() > ID_LIST_MAX {
        return Err(ApiError::invalid("bad track list"));
    }
    let mut c = vec![
        json!("playlistcontrol"),
        json!(if add { "cmd:add" } else { "cmd:load" }),
        json!(format!("track_id:{list}")),
    ];
    if let (false, Some(i)) = (add, play_index) {
        c.push(json!(format!("play_index:{i}")));
    }
    Ok(c)
}

/// Split ids, in order, into lists whose comma-separated form fits `max` characters.
pub fn chunk_ids(ids: &[i64], max: usize) -> Vec<Vec<i64>> {
    let mut out = Vec::new();
    let mut cur: Vec<i64> = Vec::new();
    let mut len = 0;
    for &v in ids {
        let n = v.to_string().len();
        if !cur.is_empty() && len + 1 + n > max {
            out.push(std::mem::take(&mut cur));
            len = 0;
        }
        len += usize::from(!cur.is_empty()) + n;
        cur.push(v);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// What to play.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Selection {
    Album { id: i64 },
    Track { id: i64 },
    Artist { id: i64 },
    Playlist { id: i64 },
    Genre { id: i64 },
    Year { year: u32 },
    Folder { id: i64 },
}

impl Selection {
    /// The `key:value` selector, checked.
    fn selector(self) -> Result<String, ApiError> {
        Ok(match self {
            Selection::Album { id: v } => format!("album_id:{}", id(v)?),
            Selection::Track { id: v } => format!("track_id:{}", id(v)?),
            Selection::Artist { id: v } => format!("artist_id:{}", id(v)?),
            Selection::Playlist { id: v } => format!("playlist_id:{}", id(v)?),
            Selection::Genre { id: v } => format!("genre_id:{}", id(v)?),
            Selection::Year { year: y } => format!("year:{}", year(y)?),
            Selection::Folder { id: v } => format!("folder_id:{}", id(v)?),
        })
    }
}

/// Where it goes: replace the queue and play, play next, or add to the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Placement {
    PlayNow,
    PlayNext,
    AddToQueue,
}

pub fn enqueue(
    sel: Selection,
    placement: Placement,
    play_index: Option<u32>,
) -> Result<Command, ApiError> {
    let verb = match placement {
        Placement::PlayNow => "load",
        Placement::PlayNext => "insert",
        Placement::AddToQueue => "add",
    };
    let mut c = vec![
        json!("playlistcontrol"),
        json!(format!("cmd:{verb}")),
        json!(sel.selector()?),
    ];
    if let (Placement::PlayNow, Some(i)) = (placement, play_index) {
        c.push(json!(format!("play_index:{i}")));
    }
    Ok(c)
}

/// Play, play next or add a favourite (radio stations, tracks, app items).
pub fn play_favourite(item: &str, placement: Placement) -> Result<Command, ApiError> {
    let verb = match placement {
        Placement::PlayNow => "play",
        Placement::PlayNext => "insert",
        Placement::AddToQueue => "add",
    };
    Ok(vec![
        json!("favorites"),
        json!("playlist"),
        json!(verb),
        json!(format!("item_id:{}", item_id(item)?)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> LibraryFilter {
        LibraryFilter::default()
    }

    #[test]
    fn same_shapes_as_the_web_app() {
        assert_eq!(
            albums(0, 100, AlbumSort::Title, None, &none()).unwrap(),
            vec![
                json!("albums"),
                json!(0),
                json!(100),
                json!("tags:aljySw"),
                json!("sort:album")
            ]
        );
        assert_eq!(
            enqueue(Selection::Album { id: 7 }, Placement::PlayNow, Some(2)).unwrap(),
            vec![
                json!("playlistcontrol"),
                json!("cmd:load"),
                json!("album_id:7"),
                json!("play_index:2")
            ]
        );
        assert_eq!(
            enqueue(Selection::Track { id: 9 }, Placement::PlayNext, Some(2)).unwrap(),
            vec![
                json!("playlistcontrol"),
                json!("cmd:insert"),
                json!("track_id:9")
            ]
        );
        assert_eq!(seek(12.345).unwrap(), vec![json!("time"), json!(12.3)]);
        assert_eq!(
            volume(250),
            vec![json!("mixer"), json!("volume"), json!(100)]
        );
        assert_eq!(
            fixed_output_level(true),
            vec![
                json!("playerpref"),
                json!("digitalVolumeControl"),
                json!("0")
            ]
        );
        assert_eq!(
            fixed_output_level(false),
            vec![
                json!("playerpref"),
                json!("digitalVolumeControl"),
                json!("1")
            ]
        );
        assert_eq!(queue(0, 10_000)[2], json!(500));
        assert_eq!(artists(0, 0, None, &none()).unwrap()[2], json!(1));
    }

    #[test]
    fn browse_builders_match_the_web_app() {
        // Parameters in the web app's order: search, then genre, year, artist,
        // compilation, role, library.
        let all = LibraryFilter {
            genre_id: Some(4),
            year: Some(1999),
            artist_id: Some(3),
            compilation: Some(true),
            role: Some(ArtistRole::Composer),
            library_id: Some("ab12".into()),
        };
        assert_eq!(
            albums(10, 60, AlbumSort::Newest, Some(" x "), &all).unwrap(),
            vec![
                json!("albums"),
                json!(10),
                json!(60),
                json!("tags:aljySw"),
                json!("sort:new"),
                json!("search:x"),
                json!("genre_id:4"),
                json!("year:1999"),
                json!("artist_id:3"),
                json!("compilation:1"),
                json!("role_id:COMPOSER"),
                json!("library_id:ab12"),
            ]
        );
        // Artists take only genre, role and library.
        assert_eq!(
            artists(0, 200, None, &all).unwrap(),
            vec![
                json!("artists"),
                json!(0),
                json!(200),
                json!("genre_id:4"),
                json!("role_id:COMPOSER"),
                json!("library_id:ab12"),
            ]
        );
        assert_eq!(
            has_role(ArtistRole::Band, None).unwrap(),
            vec![json!("artists"), json!(0), json!(1), json!("role_id:BAND")]
        );
        assert_eq!(
            genres(0, 100, Some("ab12"), Some("ja")).unwrap(),
            vec![
                json!("genres"),
                json!(0),
                json!(100),
                json!("search:ja"),
                json!("library_id:ab12")
            ]
        );
        assert_eq!(
            genre_by_id(4).unwrap(),
            vec![json!("genres"), json!(0), json!(1), json!("genre_id:4")]
        );
        assert_eq!(
            years(0, 100, None).unwrap(),
            vec![json!("years"), json!(0), json!(100), json!("hasAlbums:1")]
        );
        assert_eq!(
            music_folder(0, 200, None).unwrap(),
            vec![
                json!("musicfolder"),
                json!(0),
                json!(200),
                json!("tags:cdt")
            ]
        );
        assert_eq!(
            music_folder(0, 200, Some(12)).unwrap(),
            vec![
                json!("musicfolder"),
                json!(0),
                json!(200),
                json!("folder_id:12"),
                json!("tags:cdt")
            ]
        );
        assert_eq!(libraries(), vec![json!("libraries")]);
        assert_eq!(sync_groups(), vec![json!("syncgroups"), json!("?")]);
        assert_eq!(
            favourites(0, 500, Some("f047f379.3")).unwrap(),
            vec![
                json!("favorites"),
                json!("items"),
                json!(0),
                json!(500),
                json!("item_id:f047f379.3")
            ]
        );
        assert_eq!(
            playlist_tracks(5).unwrap(),
            vec![
                json!("playlists"),
                json!("tracks"),
                json!(0),
                json!(500),
                json!("playlist_id:5"),
                json!(TRACK_TAGS)
            ]
        );
        assert_eq!(
            artist_albums(3, Some(ArtistRole::AlbumArtist)).unwrap()[6],
            json!("role_id:ALBUMARTIST")
        );
        assert_eq!(
            play_favourite("f0.1", Placement::PlayNext).unwrap(),
            vec![
                json!("favorites"),
                json!("playlist"),
                json!("insert"),
                json!("item_id:f0.1")
            ]
        );
        assert_eq!(
            home_menu(),
            vec![json!("menu"), json!(0), json!(500), json!("direct:1")]
        );
        for (sel, want) in [
            (Selection::Playlist { id: 5 }, "playlist_id:5"),
            (Selection::Genre { id: 4 }, "genre_id:4"),
            (Selection::Year { year: 0 }, "year:0"),
            (Selection::Folder { id: 12 }, "folder_id:12"),
        ] {
            assert_eq!(
                enqueue(sel, Placement::AddToQueue, None).unwrap()[2],
                json!(want)
            );
        }
        assert_eq!(
            InfoKind::Year.selector(1999).unwrap(),
            ("year".into(), "1999".into())
        );
        assert_eq!(InfoKind::Folder.command(), "folderinfo");
    }

    #[test]
    fn bad_ids_and_text_never_leave_the_device() {
        assert!(id(0).is_err());
        assert!(id(-3).is_err());
        assert!(id(i64::MAX).is_err());
        assert!(album_tracks(0).is_err());
        assert!(enqueue(Selection::Artist { id: -1 }, Placement::AddToQueue, None).is_err());
        assert!(enqueue(Selection::Year { year: 10_000 }, Placement::PlayNow, None).is_err());
        assert!(enqueue(Selection::Folder { id: 0 }, Placement::PlayNow, None).is_err());
        assert!(seek(f64::NAN).is_err());
        assert!(seek(f64::INFINITY).is_err());
        assert_eq!(seek(-5.0).unwrap()[1], json!(0.0));
        assert!(search("   ", 10).is_err());
        assert_eq!(text("a\r\nb\u{0}"), "a  b");
        assert_eq!(text(&"x".repeat(1000)).chars().count(), 200);
        // An empty search is no search at all.
        assert_eq!(
            albums(0, 10, AlbumSort::Title, Some("  "), &none())
                .unwrap()
                .len(),
            5
        );
    }

    /// Classical works (issue #56): the shapes the gateway's allow-list takes, built from
    /// checked ids only.
    #[test]
    fn works_commands_carry_ids_and_a_search_term_only() {
        assert_eq!(
            works_count(None).unwrap(),
            vec![json!("works"), json!(0), json!(1)]
        );
        assert_eq!(
            works_count(Some("1a2b3c4d")).unwrap(),
            vec![
                json!("works"),
                json!(0),
                json!(1),
                json!("library_id:1a2b3c4d")
            ]
        );
        assert_eq!(
            works(
                50,
                9999,
                Some(" symphony\n "),
                &LibraryFilter {
                    genre_id: Some(3),
                    // Not a filter of works: left out, never sent.
                    year: Some(1975),
                    ..none()
                }
            )
            .unwrap(),
            vec![
                json!("works"),
                json!(50),
                json!(MAX_PAGE),
                json!("search:symphony"),
                json!("genre_id:3"),
            ]
        );
        assert_eq!(works(0, 10, Some("  "), &none()).unwrap().len(), 3);
        assert_eq!(
            composer_works(7, None).unwrap(),
            vec![
                json!("works"),
                json!(0),
                json!(MAX_PAGE),
                json!("artist_id:7"),
                json!("role_id:COMPOSER"),
            ]
        );
        assert_eq!(
            work_by_id(12).unwrap(),
            vec![json!("works"), json!(0), json!(1), json!("work_id:12")]
        );
        assert_eq!(
            work_recordings(12, None).unwrap(),
            vec![
                json!("albums"),
                json!(0),
                json!(MAX_PAGE),
                json!(RECORDING_TAGS),
                json!("work_id:12"),
            ]
        );
        assert_eq!(
            recording_tracks(12, 3).unwrap(),
            vec![
                json!("titles"),
                json!(0),
                json!(MAX_PAGE),
                json!(ALBUM_TRACK_TAGS),
                json!("sort:tracknum"),
                json!("album_id:3"),
                json!("work_id:12"),
            ]
        );
        // LMS's "every work" (-1) and anything else that is not an id never leave.
        for bad in [0, -1, i64::MIN, i64::MAX] {
            assert!(composer_works(bad, None).is_err(), "{bad}");
            assert!(work_by_id(bad).is_err(), "{bad}");
            assert!(work_recordings(bad, None).is_err(), "{bad}");
            assert!(recording_tracks(bad, 3).is_err(), "{bad}");
            assert!(recording_tracks(12, bad).is_err(), "{bad}");
        }
        for bad in ["../x", "", "zz", "1a2b library_id:3c"] {
            assert!(works_count(Some(bad)).is_err(), "{bad}");
            assert!(composer_works(7, Some(bad)).is_err(), "{bad}");
            assert!(work_recordings(12, Some(bad)).is_err(), "{bad}");
        }
        // The tags asked for are letters and digits, as the gateway requires.
        for tags in [
            STATUS_TAGS,
            QUEUE_LIST_TAGS,
            ALBUM_TRACK_TAGS,
            RECORDING_TAGS,
        ] {
            let t = tags.strip_prefix("tags:").unwrap();
            assert!(t.bytes().all(|b| b.is_ascii_alphanumeric()), "{tags}");
        }
        for t in ["b", "h", "1"] {
            assert!(STATUS_TAGS.contains(t) && ALBUM_TRACK_TAGS.contains(t));
        }
    }

    /// Filter values are checked: nothing malformed is ever sent.
    #[test]
    fn hostile_filters_and_item_ids_are_refused() {
        for bad in [
            LibraryFilter {
                library_id: Some("../x".into()),
                ..none()
            },
            LibraryFilter {
                library_id: Some(String::new()),
                ..none()
            },
            LibraryFilter {
                library_id: Some("a".repeat(33)),
                ..none()
            },
            LibraryFilter {
                library_id: Some("ab12 library_id:cd".into()),
                ..none()
            },
            LibraryFilter {
                genre_id: Some(0),
                ..none()
            },
            LibraryFilter {
                year: Some(12_345),
                ..none()
            },
            LibraryFilter {
                artist_id: Some(-7),
                ..none()
            },
        ] {
            assert!(
                albums(0, 10, AlbumSort::Title, None, &bad).is_err(),
                "{bad:?}"
            );
        }
        assert!(genres(0, 10, Some("zz"), None).is_err());
        assert!(years(0, 10, Some("x/y")).is_err());
        assert!(music_folder(0, 10, Some(0)).is_err());
        assert!(playlist_tracks(-1).is_err());
        assert!(genre_by_id(0).is_err());
        for bad in ["", "a b", "a:b", "../x", "x\u{0}", &"a".repeat(129)] {
            assert!(item_id(bad).is_err(), "{bad:?}");
            assert!(favourites(0, 10, Some(bad)).is_err(), "{bad:?}");
            assert!(play_favourite(bad, Placement::PlayNow).is_err(), "{bad:?}");
        }
        for bad in ["", "Spotty", "a-b", "a b", "../x", &"a".repeat(65)] {
            assert!(app_command(bad).is_err(), "{bad:?}");
        }
        assert!(app_command("bbc_sounds2").is_ok());
        assert!(InfoKind::Year.selector(-1).is_err());
        assert!(InfoKind::Year.selector(10_000).is_err());
        assert!(InfoKind::Track.selector(0).is_err());
    }

    #[test]
    fn sleep_and_status_shapes_match_the_web_app() {
        assert_eq!(sleep(1800), vec![json!("sleep"), json!(1800)]);
        assert_eq!(sleep(0), vec![json!("sleep"), json!(0)]);
        assert_eq!(sleep(u32::MAX), vec![json!("sleep"), json!(86_400)]);
        assert_eq!(
            status(),
            vec![json!("status"), json!("-"), json!(2), json!(STATUS_TAGS)]
        );
        assert_eq!(
            queue_times(4),
            vec![json!("status"), json!(4), json!(500), json!("tags:de")]
        );
    }

    #[test]
    fn queue_edit_and_sync_shapes_match_the_web_app() {
        assert_eq!(
            remove_from_queue(2),
            vec![json!("playlist"), json!("delete"), json!(2)]
        );
        assert_eq!(
            move_in_queue(3, 0),
            vec![json!("playlist"), json!("move"), json!(3), json!(0)]
        );
        assert_eq!(clear_queue(), vec![json!("playlist"), json!("clear")]);
        assert_eq!(
            sync_with("AA:BB:CC:DD:EE:01").unwrap(),
            vec![json!("sync"), json!("aa:bb:cc:dd:ee:01")]
        );
        assert_eq!(unsync(), vec![json!("sync"), json!("-")]);
        for bad in ["", "-", "all", "aa:bb:cc:dd:ee", "aa:bb:cc:dd:ee:01 x"] {
            assert!(sync_with(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            load_tracks(&[11, 12, 13], false, Some(1)).unwrap(),
            vec![
                json!("playlistcontrol"),
                json!("cmd:load"),
                json!("track_id:11,12,13"),
                json!("play_index:1")
            ]
        );
        // `add` never takes a play index.
        assert_eq!(
            load_tracks(&[14, 15], true, Some(1)).unwrap(),
            vec![
                json!("playlistcontrol"),
                json!("cmd:add"),
                json!("track_id:14,15")
            ]
        );
    }

    #[test]
    fn track_lists_are_checked_and_fit_the_gateway() {
        assert!(load_tracks(&[], false, None).is_err());
        assert!(load_tracks(&[1, 0], false, None).is_err());
        assert!(load_tracks(&[-108_699_300_821_096], false, None).is_err());
        let long: Vec<i64> = (0..30).map(|i| 9_000_000 + i).collect();
        assert!(load_tracks(&long, true, None).is_err());
        let chunks = chunk_ids(&long, ID_LIST_MAX);
        assert!(chunks.len() > 1);
        assert_eq!(chunks.concat(), long, "order kept, nothing lost");
        for c in &chunks {
            assert!(load_tracks(c, true, None).is_ok());
        }
        // Exactly at the limit: 25 seven-digit ids and 24 commas = 199 characters.
        let fits: Vec<i64> = (0..25).map(|i| 1_000_000 + i).collect();
        assert_eq!(chunk_ids(&fits, ID_LIST_MAX).len(), 1);
        assert!(chunk_ids(&[], ID_LIST_MAX).is_empty());
        // An id longer than the limit on its own still gets a list (and is refused later).
        assert_eq!(chunk_ids(&[123_456], 3), vec![vec![123_456]]);
    }

    #[test]
    fn library_and_queue_part_two_shapes() {
        assert_eq!(
            search(" blue ", 20).unwrap(),
            vec![
                json!("search"),
                json!(0),
                json!(20),
                json!("term:blue"),
                json!("extended:1")
            ]
        );
        assert_eq!(
            search_tracks("blue", 100, 50).unwrap(),
            vec![
                json!("titles"),
                json!(100),
                json!(50),
                json!(TRACK_TAGS),
                json!("search:blue")
            ]
        );
        assert_eq!(
            search_playlists("road", 0, 9999).unwrap(),
            vec![
                json!("playlists"),
                json!(0),
                json!(500),
                json!("search:road")
            ]
        );
        assert_eq!(
            track_credits(7).unwrap(),
            vec![
                json!("titles"),
                json!(0),
                json!(1),
                json!("track_id:7"),
                json!("tags:AS")
            ]
        );
        assert_eq!(
            albums_in_role(3, ArtistRole::Conductor, Some("ab12")).unwrap(),
            vec![
                json!("albums"),
                json!(0),
                json!(1),
                json!("artist_id:3"),
                json!("role_id:CONDUCTOR"),
                json!("library_id:ab12")
            ]
        );
        assert_eq!(
            album_index(&LibraryFilter {
                compilation: Some(true),
                ..none()
            })
            .unwrap(),
            vec![
                json!("albums"),
                json!(0),
                json!(1),
                json!("tags:Z"),
                json!("sort:album"),
                json!("compilation:1")
            ]
        );
        assert_eq!(
            artist_index(&LibraryFilter {
                role: Some(ArtistRole::AlbumArtist),
                year: Some(1999),
                ..none()
            })
            .unwrap(),
            vec![
                json!("artists"),
                json!(0),
                json!(1),
                json!("tags:Z"),
                json!("role_id:ALBUMARTIST")
            ]
        );
        assert_eq!(
            queue_list(0, 200),
            vec![
                json!("status"),
                json!(0),
                json!(200),
                json!("tags:alcdJKjetib")
            ]
        );
    }

    /// Nothing malformed leaves the device from the new builders either.
    #[test]
    fn library_and_queue_part_two_refuse_bad_input() {
        for bad in ["", "   ", "\u{0}\r\n"] {
            assert!(search(bad, 10).is_err(), "{bad:?}");
            assert!(search_tracks(bad, 0, 10).is_err(), "{bad:?}");
            assert!(search_playlists(bad, 0, 10).is_err(), "{bad:?}");
        }
        // Control characters can't smuggle a second parameter in.
        assert_eq!(
            search_tracks("a\ntrack_id:1", 0, 10).unwrap()[4],
            json!("search:a track_id:1")
        );
        assert!(track_credits(0).is_err());
        assert!(track_credits(-1).is_err());
        assert!(albums_in_role(0, ArtistRole::Band, None).is_err());
        assert!(albums_in_role(3, ArtistRole::Band, Some("../x")).is_err());
        assert!(
            album_index(&LibraryFilter {
                genre_id: Some(-4),
                ..none()
            })
            .is_err()
        );
        assert!(
            artist_index(&LibraryFilter {
                library_id: Some("zz".into()),
                ..none()
            })
            .is_err()
        );
    }

    #[test]
    fn player_ids() {
        assert_eq!(player_id("AA:BB:CC:DD:EE:01").unwrap(), "aa:bb:cc:dd:ee:01");
        for bad in [
            "",
            "aa:bb:cc:dd:ee",
            "aa:bb:cc:dd:ee:0g",
            "aa-bb-cc-dd-ee-01",
            "aa:bb:cc:dd:ee:01 ",
            "aa:bb:cc:dd:ee:01:02",
            "../../etc/passwd",
        ] {
            assert!(player_id(bad).is_err(), "{bad}");
        }
    }
}
