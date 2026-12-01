//! What a remote user may ask LMS to do: the JSON-RPC allow-list.
//!
//! Default deny. A request is `{player, cmd}`, with `cmd` LMS's command array (for example
//! `["albums", 0, 50, "tags:al"]`). It is allowed only if:
//! - the command (and sub-command) is in the table for the caller's role;
//! - every positional argument has the expected form;
//! - every `key:value` parameter uses a key allowed for that command, with a well-formed
//!   value;
//! - for player commands, the caller may control the player (and, for `sync`, the other
//!   player too).
//!
//! Responses are filtered too ([`filter_response`]): LAN addresses, server identifiers and
//! URLs (which include file paths and stream credentials) never leave the gateway.

use std::collections::HashSet;

use serde_json::Value;

use crate::accounts::Role;

mod hosts;
pub(crate) use hosts::{authority_host, host_is_local, ip_is_local};

/// Largest page a client may request.
pub const MAX_PAGE: u64 = 500;
const MAX_ARGS: usize = 16;
const MAX_ARG_LEN: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denied(pub String);

fn deny<T>(why: impl Into<String>) -> Result<T, Denied> {
    Err(Denied(why.into()))
}

/// What the caller is allowed to do, as the policy needs it.
pub trait Caller {
    fn role(&self) -> Role;
    fn may_control(&self, player: &str) -> bool;
    /// Is this the calling device's own player (the MAC the gateway gave the device)?
    /// Callers without a player of their own answer no.
    fn is_own_player(&self, _player: &str) -> bool {
        false
    }
}

/// A validated request, ready to send to LMS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// Player MAC, or empty for server queries.
    pub player: String,
    pub cmd: Vec<String>,
    /// How to filter the response.
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Ordinary response; strip sensitive fields.
    Plain,
    /// `players` / `serverstatus`: also drop players the caller may not control.
    PlayerList,
    /// `apps` / `radios`: also learn the app commands listed.
    AppMenu,
    /// `menu`: the player's home menu, cut down to library and plugin entries.
    HomeMenu,
}

/// Normalise one argument: strings and integers only, bounded, printable.
fn arg(v: &Value) -> Result<String, Denied> {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) if n.is_i64() || n.is_u64() => n.to_string(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.is_finite() && (0.0..1e7).contains(&f) => n.to_string(),
            _ => return deny("bad number"),
        },
        _ => return deny("arguments must be strings or numbers"),
    };
    if s.len() > MAX_ARG_LEN {
        return deny("argument too long");
    }
    if s.chars().any(|c| c.is_control()) {
        return deny("control characters not allowed");
    }
    Ok(s)
}

fn is_uint(s: &str) -> bool {
    !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_ids(s: &str) -> bool {
    // A single id or a comma-separated list of ids.
    !s.is_empty() && s.len() <= 200 && s.split(',').all(is_uint)
}

fn is_signed_num(s: &str) -> bool {
    let t = s.strip_prefix(['+', '-']).unwrap_or(s);
    !t.is_empty()
        && t.len() <= 10
        && t.chars().all(|c| c.is_ascii_digit() || c == '.')
        && t.matches('.').count() <= 1
}

/// LMS player ids are MAC addresses.
pub fn is_player_id(s: &str) -> bool {
    s.len() == 17
        && s.split(':').count() == 6
        && s.split(':')
            .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Validation for a `key:value` parameter's value.
#[derive(Clone, Copy)]
enum V {
    Ids,
    Uint,
    Bool,
    /// Free text (search terms, names), already bounded and printable; see [`text_ok`].
    Text,
    /// LMS response tags: letters only.
    Tags,
    /// Sort orders: a fixed vocabulary.
    Sort,
    /// Opaque menu/item ids from LMS (e.g. `b99447ab.1`).
    ItemId,
    /// One of a fixed set of words.
    OneOf(&'static [&'static str]),
    /// LMS virtual library ids: short lower- or upper-case hex (LMS derives them from an MD5).
    Hex,
}

/// Contributor roles LMS browses by (`role_id:`). LMS fails outright on a name it doesn't
/// know, so only these are passed on.
const ROLES: &[&str] = &[
    "ALBUMARTIST",
    "ARTIST",
    "COMPOSER",
    "CONDUCTOR",
    "BAND",
    "TRACKARTIST",
];

fn value_ok(v: V, s: &str) -> bool {
    match v {
        V::Ids => is_ids(s),
        V::Uint => is_uint(s),
        V::Bool => s == "0" || s == "1",
        V::Text => !s.is_empty() && typed_text_ok(s),
        V::Tags => !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric()),
        V::Sort => matches!(
            s,
            "album"
                | "artflow"
                | "artistalbum"
                | "yearalbum"
                | "yearartistalbum"
                | "new"
                | "random"
                | "title"
                | "tracknum"
                | "albumtrack"
                | "artisttrack"
                | "id"
        ),
        V::ItemId => {
            s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        }
        V::OneOf(set) => set.contains(&s),
        V::Hex => !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_hexdigit()),
    }
}

/// Free text a client sends (search terms, names, typed input): never something LMS or a
/// plugin could take for a location on the server or the home network. Refused: anything
/// [`sensitive_text`] recognises (a `file:` URL, a URL to a local host, a bare LAN address,
/// an absolute or Windows path), control characters, and any URL other than http(s).
/// Public http(s) URLs pass, since some apps search by feed URL; ordinary text ("AC/DC",
/// "Live 1990/91") passes too.
pub(crate) fn text_ok(s: &str) -> bool {
    !s.chars().any(char::is_control) && !sensitive_value(s) && !has_non_web_url(s)
}

/// Free text the user typed (search terms, playlist names, a plugin's search box): as
/// [`text_ok`], and any http(s) URL in it may name no port other than 80 or 443. LMS's own
/// web UI and CLI listen on other ports, and no feed or search a plugin is asked for needs
/// one. Values LMS itself offered in a menu are not held to this (a radio stream on port
/// 8000 is ordinary there). The host's resolved addresses are checked separately (see
/// `crate::art::first_resolving_local`), since that needs a lookup.
pub(crate) fn typed_text_ok(s: &str) -> bool {
    text_ok(s) && web_url_authorities(s).into_iter().all(standard_port)
}

/// The authorities (`user@host:port`) of the http(s) URLs in some text.
pub(crate) fn web_url_authorities(s: &str) -> Vec<&str> {
    let lower = s.to_ascii_lowercase();
    lower
        .match_indices("://")
        .filter(|(i, _)| matches!(url_scheme(&lower, *i), "http" | "https"))
        .map(|(i, _)| {
            // ASCII lower-casing keeps byte offsets, so `s` can be sliced where `lower` was.
            let rest = &s[i + 3..];
            let end = rest
                .find(|c: char| c.is_whitespace() || "/?#\"'<>()\\".contains(c))
                .unwrap_or(rest.len());
            &rest[..end]
        })
        .collect()
}

/// The host names (percent-decoded, without port or brackets) of the http(s) URLs in some
/// text, for resolving.
pub(crate) fn web_url_hosts(s: &str) -> Vec<String> {
    web_url_authorities(s)
        .into_iter()
        .map(|a| hosts::percent_decoded(authority_host(a).trim_end_matches([',', ';'])))
        .collect()
}

/// No port, or 80 or 443 (a sentence's trailing punctuation aside).
fn standard_port(authority: &str) -> bool {
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let port = match hostport.strip_prefix('[') {
        Some(v6) => match v6.split_once(']') {
            Some((_, after)) => after.strip_prefix(':'),
            None => return false,
        },
        None => hostport.split_once(':').map(|(_, p)| p),
    };
    port.is_none_or(|p| matches!(p.trim_end_matches(['.', ',', ';']), "" | "80" | "443"))
}

/// A `scheme://` other than http or https.
fn has_non_web_url(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower
        .match_indices("://")
        .any(|(i, _)| !matches!(url_scheme(&lower, i), "http" | "https"))
}

/// Check the `key:value` parameters after the positional ones.
fn params(rest: &[String], allowed: &[(&str, V)]) -> Result<(), Denied> {
    let mut seen = HashSet::new();
    for p in rest {
        let Some((k, v)) = p.split_once(':') else {
            return deny(format!("unexpected argument {p:?}"));
        };
        let Some((_, rule)) = allowed.iter().find(|(name, _)| *name == k) else {
            return deny(format!("parameter {k:?} not allowed here"));
        };
        if !seen.insert(k) {
            return deny(format!("parameter {k:?} repeated"));
        }
        if !value_ok(*rule, v) {
            return deny(format!("bad value for {k}"));
        }
    }
    Ok(())
}

/// `start count` paging, bounded.
fn paging(a: &[String]) -> Result<(), Denied> {
    match a {
        [start, count, ..] if is_uint(start) && is_uint(count) => {
            if count.parse::<u64>().unwrap_or(u64::MAX) > MAX_PAGE {
                deny(format!("count over {MAX_PAGE}"))
            } else {
                Ok(())
            }
        }
        _ => deny("expected start and count"),
    }
}

const LIBRARY: &[(&str, V)] = &[("library_id", V::Hex)];

fn with<'a>(base: &'a [(&'a str, V)], extra: &'a [(&'a str, V)]) -> Vec<(&'a str, V)> {
    base.iter().chain(extra).copied().collect()
}

/// Check a request against the policy.
pub fn check(
    caller: &impl Caller,
    player: &str,
    raw: &[Value],
    apps: &HashSet<String>,
) -> Result<Checked, Denied> {
    if raw.is_empty() || raw.len() > MAX_ARGS {
        return deny("bad command length");
    }
    let cmd: Vec<String> = raw.iter().map(arg).collect::<Result<_, _>>()?;
    let c: Vec<&str> = cmd.iter().map(String::as_str).collect();
    let server = |kind| {
        Ok(Checked {
            player: String::new(),
            cmd: cmd.clone(),
            kind,
        })
    };

    // --- Server queries (no player) -----------------------------------------
    let query = match c[0] {
        "serverstatus" | "players" => {
            paging(&cmd[1..])?;
            params(&cmd[3..], &[])?;
            Some(Kind::PlayerList)
        }
        "artists" => {
            paging(&cmd[1..])?;
            params(
                &cmd[3..],
                &with(
                    LIBRARY,
                    &[
                        ("search", V::Text),
                        ("genre_id", V::Ids),
                        ("album_id", V::Ids),
                        ("year", V::Uint),
                        ("role_id", V::OneOf(ROLES)),
                        ("tags", V::Tags),
                    ],
                ),
            )?;
            Some(Kind::Plain)
        }
        "albums" => {
            paging(&cmd[1..])?;
            params(
                &cmd[3..],
                &with(
                    LIBRARY,
                    &[
                        ("search", V::Text),
                        ("genre_id", V::Ids),
                        ("artist_id", V::Ids),
                        ("album_id", V::Ids),
                        ("track_id", V::Ids),
                        ("year", V::Uint),
                        ("sort", V::Sort),
                        ("tags", V::Tags),
                        ("role_id", V::OneOf(ROLES)),
                        ("compilation", V::Bool),
                        // The recordings of one work (LMS 9+): a row per album and
                        // performance. One id, never LMS's `-1` ("every work").
                        ("work_id", V::Uint),
                        ("composer_id", V::Uint),
                    ],
                ),
            )?;
            Some(Kind::Plain)
        }
        // LMS 9's works (composer and title, from the files' WORK tags): ids, numbers and
        // a search term only.
        "works" => {
            paging(&cmd[1..])?;
            params(
                &cmd[3..],
                &with(
                    LIBRARY,
                    &[
                        ("search", V::Text),
                        ("genre_id", V::Ids),
                        ("artist_id", V::Ids),
                        ("album_id", V::Ids),
                        ("work_id", V::Ids),
                        ("year", V::Uint),
                        ("role_id", V::OneOf(ROLES)),
                        ("tags", V::Tags),
                    ],
                ),
            )?;
            Some(Kind::Plain)
        }
        "titles" | "tracks" => {
            paging(&cmd[1..])?;
            params(
                &cmd[3..],
                &with(
                    LIBRARY,
                    &[
                        ("search", V::Text),
                        ("genre_id", V::Ids),
                        ("artist_id", V::Ids),
                        ("album_id", V::Ids),
                        // Tracks by id (listening history, stations): ids only.
                        ("track_id", V::Ids),
                        ("year", V::Uint),
                        ("sort", V::Sort),
                        ("tags", V::Tags),
                        // A contributor's tracks in one role (tappable credits).
                        ("role_id", V::OneOf(ROLES)),
                        // LMS's work parameters (`work_id:`, `performance:` which is free
                        // text, `ignore_work_tracks:`) are not let through: a recording's
                        // tracks are its album's, matched by the client.
                    ],
                ),
            )?;
            Some(Kind::Plain)
        }
        "genres" => {
            paging(&cmd[1..])?;
            params(
                &cmd[3..],
                &with(
                    LIBRARY,
                    &[
                        ("search", V::Text),
                        ("genre_id", V::Uint),
                        ("artist_id", V::Ids),
                        ("album_id", V::Ids),
                        ("year", V::Uint),
                        ("tags", V::Tags),
                    ],
                ),
            )?;
            Some(Kind::Plain)
        }
        "years" => {
            paging(&cmd[1..])?;
            params(&cmd[3..], &with(LIBRARY, &[("hasAlbums", V::Bool)]))?;
            Some(Kind::Plain)
        }
        "search" => {
            paging(&cmd[1..])?;
            params(&cmd[3..], &[("term", V::Text), ("extended", V::Bool)])?;
            Some(Kind::Plain)
        }
        "musicfolder" => {
            paging(&cmd[1..])?;
            params(
                &cmd[3..],
                // One numeric folder id: never `url:` (a path LMS would scan) or a list.
                &[
                    ("folder_id", V::Uint),
                    ("tags", V::Tags),
                    ("return_top", V::Bool),
                ],
            )?;
            Some(Kind::Plain)
        }
        // LMS's virtual libraries (their ids and names), to browse within one.
        "libraries" if cmd.len() == 1 => Some(Kind::Plain),
        "apps" | "radios" => {
            paging(&cmd[1..])?;
            params(&cmd[3..], &[])?;
            Some(Kind::AppMenu)
        }
        "playlists" if c.get(1) == Some(&"tracks") => {
            paging(&cmd[2..])?;
            params(&cmd[4..], &[("playlist_id", V::Ids), ("tags", V::Tags)])?;
            Some(Kind::Plain)
        }
        "playlists" if c.get(1).is_some_and(|s| is_uint(s)) => {
            paging(&cmd[1..])?;
            params(&cmd[3..], &[("search", V::Text), ("tags", V::Tags)])?;
            Some(Kind::Plain)
        }
        "playlists" if matches!(c.get(1), Some(&"new" | &"rename" | &"delete" | &"edit")) => {
            // Saved playlists are shared household data: listeners may play them, not change them.
            if caller.role() != Role::Admin {
                return deny("changing playlists needs the admin role");
            }
            playlists_edit(&cmd[1..])?;
            Some(Kind::Plain)
        }
        "favorites" if c.get(1) == Some(&"items") => {
            paging(&cmd[2..])?;
            params(
                &cmd[4..],
                &[("item_id", V::ItemId), ("menu", V::OneOf(&["1"]))],
            )?;
            Some(Kind::Plain)
        }
        "syncgroups" if c.get(1) == Some(&"?") && cmd.len() == 2 => Some(Kind::Plain),
        "rescan" => {
            if caller.role() != Role::Admin {
                return deny("rescan needs the admin role");
            }
            if !(cmd.len() == 1 || (cmd.len() == 2 && matches!(c[1], "?" | "full"))) {
                return deny("bad rescan arguments");
            }
            Some(Kind::Plain)
        }
        _ => None,
    };
    if let Some(kind) = query {
        if !player.is_empty() {
            return deny("server queries take no player");
        }
        return server(kind);
    }

    // --- Player commands ----------------------------------------------------
    if !is_player_id(player) {
        return deny(format!("command {:?} not allowed", c[0]));
    }
    if !caller.may_control(player) {
        return deny("you may not control this player");
    }
    let n = cmd.len();
    let ok = match c[0] {
        "status" => {
            paging(&cmd[1..]).is_ok()
                && params(
                    &cmd[3..],
                    &[("tags", V::Tags), ("menu", V::OneOf(&["menu"]))],
                )
                .is_ok()
                || (n == 2 && c[1] == "-")
                || (n >= 3
                    && c[1] == "-"
                    && is_uint(c[2])
                    && params(&cmd[3..], &[("tags", V::Tags)]).is_ok())
        }
        "play" | "stop" => n == 1,
        "pause" => n == 1 || (n == 2 && matches!(c[1], "0" | "1")),
        "mode" => n == 2 && c[1] == "?",
        "time" => n == 2 && (c[1] == "?" || is_signed_num(c[1])),
        "power" => n == 2 && matches!(c[1], "0" | "1" | "?"),
        "sleep" => n == 2 && (c[1] == "?" || is_uint(c[1])),
        "mixer" => {
            n == 3
                && match c[1] {
                    "volume" => c[2] == "?" || is_signed_num(c[2]),
                    "muting" => matches!(c[2], "0" | "1" | "toggle" | "?"),
                    _ => false,
                }
        }
        "playlist" => match (c.get(1).copied(), n) {
            (Some("index" | "jump"), 3) => c[2] == "?" || is_signed_num(c[2]),
            (Some("move"), 4) => is_uint(c[2]) && is_uint(c[3]),
            (Some("delete"), 3) => is_uint(c[2]),
            (Some("clear"), 2) => true,
            (Some("shuffle" | "repeat"), 3) => matches!(c[2], "0" | "1" | "2" | "?"),
            (Some("tracks"), 3) => c[2] == "?",
            // Anything that takes a URL or file path (play, add, insert, load, …) is refused.
            _ => false,
        },
        "playlistcontrol" => playlistcontrol(&cmd[1..]),
        // The home menu, where plugins add entries (My Music, Radio, Extras): read-only, and
        // filtered (see `home_menu`). Its actions are then learned like any other menu's.
        "menu" => {
            paging(&cmd[1..]).is_ok() && params(&cmd[3..], &[("direct", V::OneOf(&["1"]))]).is_ok()
        }
        // Context menus ("More…") for library items; their actions are then learned.
        "trackinfo" | "albuminfo" | "artistinfo" | "genreinfo" | "yearinfo" | "playlistinfo"
        | "folderinfo"
            if c.get(1) == Some(&"items") =>
        {
            paging(&cmd[2..]).is_ok()
                && params(
                    &cmd[4..],
                    &[
                        ("track_id", V::Ids),
                        ("album_id", V::Ids),
                        ("artist_id", V::Ids),
                        ("genre_id", V::Ids),
                        ("year", V::Uint),
                        ("playlist_id", V::Ids),
                        ("folder_id", V::Ids),
                        ("menu", V::OneOf(&["1"])),
                    ],
                )
                .is_ok()
        }
        "sync" => {
            n == 2
                && (matches!(c[1], "-" | "?")
                    || (is_player_id(c[1])
                        && !c[1].eq_ignore_ascii_case(player)
                        && caller.may_control(c[1])))
        }
        // Don't Stop The Music (part of LMS): its settings menu for the player, and choosing
        // its provider (or "0", off). Nothing else of `playerpref` is reachable, and the
        // provider is a strict token, never free text.
        "dontstopthemusicsetting" => n == 1,
        // LMS's Random Mix (part of LMS) on a permitted player: start a mix of a fixed kind,
        // optionally of one genre by id, or stop it; and ask whether one is running. LMS
        // reads the mode as a regular expression, so only these words pass; no `genres:`
        // (free text) and none of Random Mix's server-wide choices (genres, library).
        "randomplay" => match (c.get(1).copied(), n) {
            (Some("disable"), 2) => true,
            (Some(mode), 2 | 3) if RANDOM_MIX_MODES.contains(&mode) => cmd[2..]
                .iter()
                .all(|p| p.strip_prefix("genre_id:").is_some_and(positive_id)),
            _ => false,
        },
        "randomplayisactive" => n == 1,
        // LMS's Volume Control setting (1 = on, 0 = output fixed at 100%), only on the
        // device's own player: a device decides how it plays itself, never how another
        // player does, permitted or not. Exactly one of these values, as a JSON string.
        "playerpref" if c.get(1) == Some(&VOLUME_CONTROL_PREF) => {
            n == 3
                && raw[2].is_string()
                && matches!(c[2], "0" | "1" | "?")
                && caller.is_own_player(player)
        }
        "playerpref" => n == 3 && c[1] == DSTM_PREF && (c[2] == "?" || dstm_provider_ok(c[2])),
        "favorites" if c.get(1) == Some(&"playlist") => {
            n >= 4
                && matches!(c[2], "play" | "add" | "insert")
                && params(&cmd[3..], &[("item_id", V::ItemId)]).is_ok()
                && cmd[3..].iter().any(|p| p.starts_with("item_id:"))
        }
        app if apps.contains(app) => match c.get(1).copied() {
            Some("items") => {
                paging(&cmd[2..]).is_ok()
                    && params(
                        &cmd[4..],
                        &[
                            ("item_id", V::ItemId),
                            ("search", V::Text),
                            ("menu", V::OneOf(&["1"])),
                        ],
                    )
                    .is_ok()
            }
            Some("playlist") => {
                n >= 4
                    && matches!(c[2], "play" | "add" | "insert")
                    && params(&cmd[3..], &[("item_id", V::ItemId)]).is_ok()
                    && cmd[3..].iter().any(|p| p.starts_with("item_id:"))
            }
            _ => false,
        },
        _ => false,
    };
    if !ok {
        return deny(format!(
            "command {:?} not allowed with these arguments",
            c[0]
        ));
    }
    Ok(Checked {
        player: player.to_string(),
        kind: response_kind(c[0]),
        cmd,
    })
}

/// How the answer to a command is filtered, by its first word: the same whichever way the
/// command got through, the fixed allow-list or a menu action LMS offered (review low: menu
/// actions were all filtered as plain answers, so a menu offering `players` or
/// `serverstatus` would have listed every player on the server). Sync groups need nothing
/// more: [`filter_response`] keeps sync information to permitted players for every kind.
pub(crate) fn response_kind(first: &str) -> Kind {
    match first {
        "serverstatus" | "players" => Kind::PlayerList,
        "apps" | "radios" => Kind::AppMenu,
        "menu" => Kind::HomeMenu,
        _ => Kind::Plain,
    }
}

/// Random Mix's kinds of mix, as its command takes them.
pub const RANDOM_MIX_MODES: &[&str] = &[
    "tracks",
    "albums",
    "contributors",
    "artists",
    "year",
    "works",
];

/// A database id: a positive decimal number without leading zeros.
fn positive_id(s: &str) -> bool {
    is_uint(s) && !s.starts_with('0')
}

/// The player preference holding LMS's Volume Control setting for the player.
pub const VOLUME_CONTROL_PREF: &str = "digitalVolumeControl";

/// The player preference holding Don't Stop The Music's provider.
pub const DSTM_PREF: &str = "plugin.dontstopthemusic:provider";

/// A Don't Stop The Music provider as LMS names them (`PLUGIN_…`: letters, digits and `_`,
/// starting with a letter, at most 64), or `0` for off.
pub fn dstm_provider_ok(s: &str) -> bool {
    s == "0"
        || ((1..=64).contains(&s.len())
            && s.as_bytes()[0].is_ascii_alphabetic()
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// Does this Don't Stop The Music provider belong to an admin-only plugin? Providers are
/// named after their plugin (e.g. `PLUGIN_AUDIOMUSEAI_…` for `audiomuseai`), so a provider
/// naming a hidden plugin's command word is treated as that plugin's.
pub fn dstm_provider_hidden(provider: &str, hidden: &HashSet<String>) -> bool {
    let p = provider.to_ascii_lowercase();
    hidden
        .iter()
        .any(|h| h.len() >= 3 && p.contains(&h.to_ascii_lowercase()))
}

/// For listeners: a request choosing an admin-only plugin's Don't Stop The Music provider.
pub fn chooses_hidden_dstm_provider(cmd: &[String], hidden: &HashSet<String>) -> bool {
    matches!(cmd, [w, pref, provider] if w == "playerpref" && pref == DSTM_PREF
        && dstm_provider_hidden(provider, hidden))
}

/// For listeners: remove admin-only plugins' providers from Don't Stop The Music's menu.
pub fn hide_dstm_providers(v: &mut Value, hidden: &HashSet<String>) {
    if hidden.is_empty() {
        return;
    }
    let Some(items) = v.get_mut("item_loop").and_then(Value::as_array_mut) else {
        return;
    };
    let before = items.len();
    items.retain(|item| {
        let Some(actions) = item.get("actions").and_then(Value::as_object) else {
            return true;
        };
        !actions.values().any(|a| {
            let words: Vec<String> = a
                .get("cmd")
                .and_then(Value::as_array)
                .map(|c| {
                    c.iter()
                        .map(|w| match w {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            chooses_hidden_dstm_provider(&words, hidden)
        })
    });
    let removed = (before - items.len()) as u64;
    if removed > 0
        && let Some(n) = v.get("count").and_then(Value::as_u64)
    {
        v["count"] = Value::from(n.saturating_sub(removed));
    }
}

/// `playlistcontrol cmd:<load|add|insert|delete> <exactly one id selector> [play_index:n]`.
fn playlistcontrol(a: &[String]) -> bool {
    let selectors = [
        "album_id",
        "artist_id",
        "track_id",
        "genre_id",
        "year",
        "playlist_id",
        "folder_id",
    ];
    let mut cmd_ok = false;
    let mut selector_count = 0;
    let mut seen = HashSet::new();
    for p in a {
        let Some((k, v)) = p.split_once(':') else {
            return false;
        };
        if !seen.insert(k) {
            return false;
        }
        match k {
            "cmd" => cmd_ok = matches!(v, "load" | "add" | "insert" | "delete"),
            "play_index" => {
                if !is_uint(v) {
                    return false;
                }
            }
            k if selectors.contains(&k) => {
                if !is_ids(v) {
                    return false;
                }
                selector_count += 1;
            }
            // url:, playlist_name:, and anything else are refused.
            _ => return false,
        }
    }
    cmd_ok && selector_count == 1
}

/// `playlists new|rename|delete|edit` with ids and names only.
fn playlists_edit(a: &[String]) -> Result<(), Denied> {
    let rules: &[(&str, V)] = match a[0].as_str() {
        "new" => &[("name", V::Text)],
        "rename" => &[
            ("playlist_id", V::Ids),
            ("newname", V::Text),
            ("dry_run", V::Bool),
        ],
        "delete" => &[("playlist_id", V::Ids)],
        "edit" => &[
            ("playlist_id", V::Ids),
            ("cmd", V::OneOf(&["up", "down", "move", "delete", "add"])),
            ("index", V::Uint),
            ("toindex", V::Uint),
            ("track_id", V::Ids),
        ],
        _ => return deny("bad playlists command"),
    };
    params(&a[1..], rules)?;
    // A name follows the rules for saving the queue (`queue_save::check_name`): no path
    // separators, `..`, leading or trailing dots, device names or invisible characters.
    for p in &a[1..] {
        if let Some((k @ ("name" | "newname"), v)) = p.split_once(':')
            && crate::queue_save::check_name(v).is_err()
        {
            return deny(format!("bad value for {k}"));
        }
    }
    let has = |k: &str| a[1..].iter().any(|p| p.starts_with(&format!("{k}:")));
    let required: &[&str] = match a[0].as_str() {
        "new" => &["name"],
        "rename" => &["playlist_id", "newname"],
        "delete" | "edit" => &["playlist_id"],
        _ => &[],
    };
    if required.iter().all(|k| has(k)) {
        Ok(())
    } else {
        deny("missing required parameter")
    }
}

/// Keys never returned to clients: LAN addresses, server identity, and URLs (which carry
/// file paths and streaming-service credentials).
const STRIPPED: &[&str] = &[
    "ip",
    "uuid",
    "httpport",
    "url",
    "mac",
    "seq_no",
    "remote_url",
    "favorites_url",
    "path",
];

/// A value that reveals the server's filesystem or home network, whatever key it is under.
/// See [`sensitive_value`].
pub(crate) fn sensitive_text(s: &str) -> bool {
    sensitive_value(s)
}

/// Does this text contain (anywhere, not only at the start, so LMS's `Location: /srv/…` and
/// `URL: http://…` info lines count):
/// - a `file:` URL;
/// - a URL of any scheme (`http`, `smb`, `nfs`, …) whose host is local (see
///   [`host_is_local`]: private, loopback, link-local or CGNAT addresses in any spelling,
///   single-label and local names, wildcard-DNS names), directly or as the target of an
///   `imageproxy/` path;
/// - a bare local IPv4 address in dotted-quad form, or local IPv6 address (`10.0.0.5:9000`,
///   `fe80::1%eth0`);
/// - an absolute filesystem path of two or more segments, other than LMS's own web paths;
/// - a Windows drive or UNC path?
///
/// Slashes inside words ("AC/DC", "1990/91", "Song / Other") are not paths, and numbers
/// such as "10.5", "v1.2.3" or "10:30" are not addresses.
fn sensitive_value(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    has_file_url(&lower)
        || has_local_url(&lower)
        || has_local_proxy_target(s)
        || hosts::has_local_ip_literal(s)
        || has_abs_path(s)
        || has_windows_path(s)
}

/// Characters after which something new (a URL or a path) can start.
fn starts_token(prev: Option<u8>) -> bool {
    prev.is_none_or(|b| b.is_ascii_whitespace() || b"\"'(<[=,;:".contains(&b))
}

fn has_file_url(lower: &str) -> bool {
    lower
        .match_indices("file:")
        .any(|(i, _)| starts_token(i.checked_sub(1).map(|j| lower.as_bytes()[j])))
}

/// The scheme in front of the `://` at byte `i` (empty if there is none).
fn url_scheme(lower: &str, i: usize) -> &str {
    let start = lower[..i]
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || "+.-".contains(*c)))
        .map_or(0, |(j, c)| j + c.len_utf8());
    &lower[start..i]
}

/// A `scheme://authority` URL, of any scheme, whose host is local.
fn has_local_url(lower: &str) -> bool {
    lower.match_indices("://").any(|(i, _)| {
        if !url_scheme(lower, i).starts_with(|c: char| c.is_ascii_alphabetic()) {
            return false;
        }
        let rest = &lower[i + 3..];
        let end = rest
            .find(|c: char| c.is_whitespace() || "/?#\"'<>()\\".contains(c))
            .unwrap_or(rest.len());
        url_host_local(&rest[..end])
    })
}

/// Is the host of a URL authority (`user@host:port`) a local one?
fn url_host_local(authority: &str) -> bool {
    host_is_local(hosts::authority_host(authority).trim_end_matches([',', ';']))
}

/// `imageproxy/<url-encoded URL>/…` whose URL is local (LMS would fetch it for us).
fn has_local_proxy_target(s: &str) -> bool {
    s.match_indices("imageproxy/").any(|(i, _)| {
        crate::art::proxy_target(&s[i..])
            .is_some_and(|url| has_local_url(&url.to_ascii_lowercase()))
    })
}

/// An absolute path of two or more segments (`/first/rest…`) starting a token, other than
/// LMS's own web paths. Linear in the length of `s` (review M3: it was quadratic, rescanning
/// to the end of the word from every slash, and every string of every LMS answer passes
/// through here): the end of the word is found once per word, and each slash looks at no
/// more than the next few segments after it.
fn has_abs_path(s: &str) -> bool {
    let b = s.as_bytes();
    // The end of the whitespace-delimited word holding the current slash.
    let mut word_end = 0;
    s.match_indices('/').any(|(i, _)| {
        if !starts_token(i.checked_sub(1).map(|j| b[j])) {
            return false;
        }
        if word_end <= i {
            // No whitespace lies between an earlier slash and `word_end`, so it is also the
            // end of this slash's word until the slash passes it.
            word_end = s[i..].find(char::is_whitespace).map_or(s.len(), |e| i + e);
        }
        let token = &s[i + 1..word_end];
        // `/first/rest…`: a first segment, a slash, then at least one more character.
        let Some(j) = token.find('/') else {
            return false;
        };
        j > 0 && j + 1 < token.len() && !lms_web_path(token)
    })
}

/// Paths of LMS's own web server (artwork and icons), which are not filesystem paths. Only
/// the first four segments decide, so no more of `p` is looked at than those (and the
/// separator after them): see [`has_abs_path`].
fn lms_web_path(p: &str) -> bool {
    let mut seg = [""; 4];
    let mut n = 0;
    for part in p.split('/') {
        // A query or fragment ends the path.
        let cut = part.find(['?', '#']);
        seg[n] = cut.map_or(part, |q| &part[..q]);
        n += 1;
        if cut.is_some() || n == seg.len() {
            break;
        }
    }
    match &seg[..n] {
        ["imageproxy", ..] | ["html", ..] => true,
        ["plugins", "cache", "icons", ..] | ["plugins", _, "html", ..] => true,
        ["music", id, _] => {
            *id == "current"
                || (!id.is_empty() && id.len() <= 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        }
        _ => false,
    }
}

fn has_windows_path(s: &str) -> bool {
    let b = s.as_bytes();
    (0..b.len()).any(|i| {
        let prev = i.checked_sub(1).map(|j| b[j]);
        let boundary = prev.is_none_or(|p| !p.is_ascii_alphanumeric());
        let drive = b[i].is_ascii_alphabetic()
            && b.get(i + 1) == Some(&b':')
            && matches!(b.get(i + 2), Some(b'\\'));
        let unc = b[i] == b'\\'
            && b.get(i + 1) == Some(&b'\\')
            && b.get(i + 2).is_some_and(u8::is_ascii_alphanumeric);
        boundary && (drive || unc)
    })
}

/// Filter a response. `may_control` hides players the caller can't use.
pub fn filter_response(kind: Kind, mut v: Value, may_control: &dyn Fn(&str) -> bool) -> Value {
    strip(&mut v);
    sync_info(&mut v, may_control);
    if kind == Kind::HomeMenu {
        home_menu(&mut v);
    }
    if kind == Kind::PlayerList
        && let Some(obj) = v.as_object_mut()
    {
        // The server's identity and history: of no use to the app, and a fingerprint for
        // anyone else. (`ip`, `uuid`, `httpport` and `mac` are stripped everywhere already.)
        obj.retain(|k, _| !SERVER_DETAILS.contains(&k.as_str()));
    }
    if kind == Kind::PlayerList
        && let Some(players) = v.get_mut("players_loop").and_then(Value::as_array_mut)
    {
        players.retain(|p| {
            p.get("playerid")
                .and_then(Value::as_str)
                .is_some_and(may_control)
        });
        let count = players.len();
        if let Some(obj) = v.as_object_mut() {
            for k in ["player count", "count"] {
                if obj.contains_key(k) {
                    obj.insert(k.to_string(), Value::from(count));
                }
            }
        }
    }
    v
}

/// `serverstatus` fields about the server itself, dropped from player lists.
const SERVER_DETAILS: &[&str] = &["lastscan", "version"];

/// Players on other servers or on mysqueezebox.com (`other_players_loop`,
/// `sn_players_loop`, and their counts) are none of a remote user's business: dropped from
/// every response, whatever else it holds.
fn other_server_key(k: &str) -> bool {
    ["other_player", "sn_player", "other player", "sn player"]
        .iter()
        .any(|p| k.starts_with(p))
}

/// Keep only permitted players in a comma-separated list of player ids.
fn permitted_ids(list: &str, may_control: &dyn Fn(&str) -> bool) -> Vec<String> {
    list.split(',')
        .map(str::trim)
        .filter(|p| may_control(&p.to_ascii_lowercase()))
        .map(str::to_string)
        .collect()
}

/// Sync information (`syncgroups ?`, `sync ?`, `status`) names players: keep only those the
/// caller may control, so other people's players stay hidden. A group's names are kept in
/// step with its members, or dropped if they can't be matched up.
fn sync_info(v: &mut Value, may_control: &dyn Fn(&str) -> bool) {
    match v {
        Value::Object(map) => {
            if let Some(members) = map
                .get("sync_members")
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                let ids: Vec<&str> = members.split(',').collect();
                let names: Option<Vec<String>> = map
                    .get("sync_member_names")
                    .and_then(Value::as_str)
                    .map(|n| n.split(',').map(str::to_string).collect());
                let keep: Vec<bool> = ids
                    .iter()
                    .map(|p| may_control(&p.trim().to_ascii_lowercase()))
                    .collect();
                let kept_ids: Vec<&str> = ids
                    .iter()
                    .zip(&keep)
                    .filter(|(_, k)| **k)
                    .map(|(p, _)| *p)
                    .collect();
                let kept_names = names.filter(|n| n.len() == ids.len()).map(|n| {
                    n.into_iter()
                        .zip(&keep)
                        .filter(|(_, k)| **k)
                        .map(|(x, _)| x)
                        .collect::<Vec<_>>()
                        .join(",")
                });
                map.remove("sync_member_names");
                if kept_ids.is_empty() {
                    map.remove("sync_members");
                } else {
                    map.insert("sync_members".into(), Value::from(kept_ids.join(",")));
                    if let Some(n) = kept_names {
                        map.insert("sync_member_names".into(), Value::from(n));
                    }
                }
            } else {
                map.remove("sync_member_names");
            }
            if let Some(slaves) = map.get("sync_slaves").and_then(Value::as_str) {
                let kept = permitted_ids(slaves, may_control);
                if kept.is_empty() {
                    map.remove("sync_slaves");
                } else {
                    map.insert("sync_slaves".into(), Value::from(kept.join(",")));
                }
            }
            if map.get("sync_master").is_some_and(|m| {
                !m.as_str()
                    .is_some_and(|m| may_control(&m.to_ascii_lowercase()))
            }) {
                map.remove("sync_master");
            }
            if let Some(s) = map.get("_sync").and_then(Value::as_str) {
                let kept = permitted_ids(s, may_control);
                let out = if kept.is_empty() {
                    "-".to_string()
                } else {
                    kept.join(",")
                };
                map.insert("_sync".into(), Value::from(out));
            }
            if let Some(groups) = map.get_mut("syncgroups_loop").and_then(Value::as_array_mut) {
                for g in groups.iter_mut() {
                    sync_info(g, may_control);
                }
                // A group the caller can see none of is no business of theirs.
                groups.retain(|g| g.get("sync_members").is_some());
            }
            for (k, x) in map.iter_mut() {
                if k != "syncgroups_loop" {
                    sync_info(x, may_control);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|x| sync_info(x, may_control)),
        _ => {}
    }
}

/// Home-menu nodes whose entries are kept: the top level, My Music, Radio, Extras and apps.
const HOME_ROOTS: &[&str] = &["home", "", "myMusic", "radios", "extras", "plugins"];

/// Home-menu entries never relayed: player and server settings, power, and entries the app
/// has its own pages for (the library, favourites, search).
fn home_entry_refused(id: &str, node: &str) -> bool {
    let refused_prefix = |s: &str| {
        ["settings", "advancedSettings", "myMusic", "playerpower"]
            .iter()
            .any(|p| s.starts_with(p))
    };
    refused_prefix(id)
        || matches!(id, "globalSearch" | "favorites" | "home")
        || node.starts_with("settings")
        || node.starts_with("advancedSettings")
}

/// Cut the home menu (`menu`) down to library and plugin entries: an entry is kept if it is
/// not refused and sits under a root node or under another kept entry (e.g. Random Mix's
/// items). Everything else, settings above all, is dropped before the device sees it, so
/// its actions are never learned.
fn home_menu(v: &mut Value) {
    let Some(items) = v.get_mut("item_loop").and_then(Value::as_array_mut) else {
        return;
    };
    let field = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    items.retain(|x| x.is_object() && !home_entry_refused(&field(x, "id"), &field(x, "node")));
    let mut kept: HashSet<String> = HOME_ROOTS.iter().map(|s| s.to_string()).collect();
    let mut keep = vec![false; items.len()];
    loop {
        let mut changed = false;
        for (i, x) in items.iter().enumerate() {
            let id = field(x, "id");
            if !keep[i] && kept.contains(&field(x, "node")) {
                keep[i] = true;
                changed |= !id.is_empty() && kept.insert(id);
            }
        }
        if !changed {
            break;
        }
    }
    let mut i = 0;
    items.retain(|_| {
        i += 1;
        keep[i - 1]
    });
    let count = items.len();
    if let Some(o) = v.as_object_mut() {
        o.insert("count".into(), Value::from(count));
    }
}

/// The plugin command a menu item or app entry belongs to: an app entry's `cmd`, or the first
/// word of any of the item's own actions.
fn item_commands(item: &Value) -> Vec<&str> {
    let mut out = Vec::new();
    if let Some(c) = item.get("cmd").and_then(Value::as_str) {
        out.push(c);
    }
    if let Some(actions) = item.get("actions").and_then(Value::as_object) {
        for a in actions.values() {
            if let Some(w) = a
                .get("cmd")
                .and_then(Value::as_array)
                .and_then(|c| c.first())
                .and_then(Value::as_str)
            {
                out.push(w);
            }
        }
    }
    out
}

/// For listeners: remove admin-only plugins from app lists, the home menu and context menus,
/// so they are neither shown nor (since actions are learned from what is shown) runnable.
pub fn hide_plugins(v: &mut Value, hidden: &HashSet<String>) {
    if hidden.is_empty() {
        return;
    }
    let Some(obj) = v.as_object_mut() else { return };
    for key in ["appss_loop", "radioss_loop", "item_loop"] {
        let Some(items) = obj.get_mut(key).and_then(Value::as_array_mut) else {
            continue;
        };
        let before = items.len();
        items.retain(|item| !item_commands(item).iter().any(|c| hidden.contains(*c)));
        let removed = before - items.len();
        if removed > 0
            && let Some(n) = obj.get("count").and_then(Value::as_u64)
        {
            obj.insert(
                "count".into(),
                Value::from(n.saturating_sub(removed as u64)),
            );
        }
    }
}

/// A menu action (`{"cmd": [...], "params": {...}}`) whose parameters carry a URL, path or
/// LAN address. It is removed whole: without them it would be a broken command.
fn poisoned_action(x: &Value) -> bool {
    let Some(o) = x.as_object() else { return false };
    if !o.contains_key("cmd") {
        return false;
    }
    o.get("params").and_then(Value::as_object).is_some_and(|p| {
        p.iter()
            .any(|(k, v)| STRIPPED.contains(&k.as_str()) || v.as_str().is_some_and(sensitive_value))
    })
}

fn strip(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.retain(|k, x| {
                !STRIPPED.contains(&k.as_str())
                    && !other_server_key(k)
                    && !x.as_str().is_some_and(sensitive_value)
                    && !poisoned_action(x)
            });
            // A menu entry whose text is a path or LAN URL (track info's "Location: …",
            // "URL: …") is dropped whole: blanking it would leave an empty, clickable entry.
            if let Some(Value::Array(items)) = map.get_mut("item_loop") {
                items.retain(|x| {
                    !x.get("text")
                        .and_then(Value::as_str)
                        .is_some_and(sensitive_value)
                });
            }
            for x in map.values_mut() {
                strip(x);
            }
        }
        Value::Array(items) => {
            for x in items.iter_mut() {
                if x.as_str().is_some_and(sensitive_value) {
                    *x = Value::String(String::new());
                } else {
                    strip(x);
                }
            }
        }
        _ => {}
    }
}

/// App commands listed in an `apps`/`radios` response (`appss_loop`/`radioss_loop`).
pub fn learn_apps(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["appss_loop", "radioss_loop"] {
        if let Some(items) = v.get(key).and_then(Value::as_array) {
            for item in items {
                if let Some(cmd) = item.get("cmd").and_then(Value::as_str)
                    && !cmd.is_empty()
                    && cmd.len() <= 64
                    && cmd
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                    && !RESERVED.contains(&cmd)
                {
                    out.push(cmd.to_string());
                }
            }
        }
    }
    out
}

/// Is this an LMS core command rather than a plugin's (never offered as a plugin)?
pub fn core_command(c: &str) -> bool {
    RESERVED.contains(&c)
        || matches!(
            c,
            "browselibrary"
                | "globalsearch"
                | "radios"
                | "apps"
                | "menu"
                | "trackinfo"
                | "albuminfo"
                | "artistinfo"
                | "jivefavorites"
                | "jiveplaylists"
        )
}

/// Core LMS commands that must never be treated as an app, whatever a menu says.
const RESERVED: &[&str] = &[
    "readdirectory",
    "pref",
    "playerpref",
    "rescan",
    "wipecache",
    "restartserver",
    "stopserver",
    "debug",
    "logging",
    "getstring",
    "playlist",
    "playlists",
    "playlistcontrol",
    "status",
    "mixer",
    "power",
    "sync",
    "sleep",
    "button",
    "ir",
    "display",
    "show",
    "client",
    "connect",
    "disconnect",
    "login",
    "listen",
    "subscribe",
    "serverstatus",
    "players",
    "favorites",
    "artwork",
    "setsncredentials",
    // The LMS plugin's own management commands: never callable remotely.
    "anywhere",
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MINE: &str = "02:4c:41:00:00:01";
    const OTHER: &str = "02:4c:41:00:00:02";
    const HOME: &str = "aa:bb:cc:dd:ee:01";

    struct Who(Role);
    impl Caller for Who {
        fn role(&self) -> Role {
            self.0
        }
        fn may_control(&self, p: &str) -> bool {
            self.0 == Role::Admin || p == MINE || p == HOME
        }
        fn is_own_player(&self, p: &str) -> bool {
            p.eq_ignore_ascii_case(MINE)
        }
    }

    fn apps() -> HashSet<String> {
        ["spotty", "bbcsounds"]
            .into_iter()
            .map(String::from)
            .collect()
    }

    fn ok(player: &str, cmd: Value) -> Checked {
        let raw = cmd.as_array().unwrap().clone();
        check(&Who(Role::Listener), player, &raw, &apps())
            .unwrap_or_else(|e| panic!("{cmd} denied: {e:?}"))
    }

    fn admin_ok(cmd: Value) {
        let raw = cmd.as_array().unwrap().clone();
        check(&Who(Role::Admin), "", &raw, &apps())
            .unwrap_or_else(|e| panic!("{cmd} denied: {e:?}"));
    }

    /// Refused even for an admin: the arguments themselves are invalid.
    fn admin_denied(cmd: Value) {
        let raw = cmd.as_array().unwrap().clone();
        assert!(
            check(&Who(Role::Admin), "", &raw, &apps()).is_err(),
            "{cmd} was allowed"
        );
    }

    fn denied(player: &str, cmd: Value) {
        let raw = cmd.as_array().unwrap().clone();
        assert!(
            check(&Who(Role::Listener), player, &raw, &apps()).is_err(),
            "{player} {cmd} was allowed"
        );
    }

    /// Every command the web app can build (web/app/tests/fixtures/commands.json, kept in
    /// step with the builders by a Vitest test) must pass the policy as a listener.
    #[test]
    fn web_app_commands_are_allowed() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../web/app/tests/fixtures/commands.json"))
                .unwrap();
        let examples = fixture.as_array().unwrap();
        assert!(examples.len() >= 30, "fixture looks truncated");
        for e in examples {
            let player = if e["player"].as_bool().unwrap() {
                MINE
            } else {
                ""
            };
            let raw = e["cmd"].as_array().unwrap().clone();
            if e["admin"].as_bool() == Some(true) {
                // Admin-only in the app too: refused for listeners, allowed for admins.
                assert!(
                    check(&Who(Role::Listener), player, &raw, &apps()).is_err(),
                    "{e}"
                );
                check(&Who(Role::Admin), player, &raw, &apps())
                    .unwrap_or_else(|err| panic!("{e} denied for admin: {err:?}"));
            } else {
                ok(player, e["cmd"].clone());
            }
        }
    }

    #[test]
    fn only_admins_change_saved_playlists() {
        let changes = [
            json!(["playlists", "new", "name:Road trip"]),
            json!(["playlists", "rename", "playlist_id:5", "newname:X"]),
            json!(["playlists", "delete", "playlist_id:5"]),
            json!([
                "playlists",
                "edit",
                "playlist_id:5",
                "cmd:delete",
                "index:0"
            ]),
            json!([
                "playlists",
                "edit",
                "playlist_id:5",
                "cmd:add",
                "track_id:9"
            ]),
        ];
        for cmd in &changes {
            let raw = cmd.as_array().unwrap().clone();
            assert!(
                check(&Who(Role::Listener), "", &raw, &apps()).is_err(),
                "listener could run {cmd}"
            );
            assert!(
                check(&Who(Role::Admin), "", &raw, &apps()).is_ok(),
                "admin refused {cmd}"
            );
        }
        // Listing and playing stay open to listeners.
        ok("", json!(["playlists", 0, 50]));
        ok("", json!(["playlists", "tracks", 0, 50, "playlist_id:5"]));
        ok(
            MINE,
            json!(["playlistcontrol", "cmd:load", "playlist_id:5"]),
        );
    }

    #[test]
    fn album_id_filter_takes_ids_only() {
        ok("", json!(["albums", 0, 1, "tags:al", "album_id:7"]));
        for bad in [
            "album_id:",
            "album_id:x",
            "album_id:7;rescan",
            "album_id:-1",
            "album_id:../7",
        ] {
            denied("", json!(["albums", 0, 1, bad]));
        }
        denied("", json!(["albums", 0, 1, "album_id:7", "album_id:8"]));
    }

    /// Classical works (issue #56): LMS 9's `works` query and the recordings of a work, by
    /// ids and a search term only. A recording's tracks are its album's, picked out by the
    /// client: LMS answers the tracks of one performance only to its free-text
    /// `performance:`, so `titles` takes no work parameter at all.
    #[test]
    fn works_are_browsed_by_ids_and_a_search_term_only() {
        ok("", json!(["works", 0, 1]));
        ok("", json!(["works", 0, 100, "search:symphony"]));
        ok(
            "",
            json!([
                "works",
                0,
                100,
                "artist_id:7",
                "role_id:COMPOSER",
                "library_id:1a2b3c4d"
            ]),
        );
        ok("", json!(["works", 0, 1, "work_id:12"]));
        ok("", json!(["works", 0, 100, "genre_id:3", "tags:Z"]));
        ok("", json!(["albums", 0, 500, "tags:lyaaSSj", "work_id:12"]));
        ok(
            "",
            json!([
                "albums",
                0,
                500,
                "tags:lyaaSSj",
                "work_id:12",
                "composer_id:7"
            ]),
        );
        // An album's tracks carry their work, grouping and performance (tags b, h, 1).
        ok(
            "",
            json!([
                "titles",
                0,
                500,
                "tags:adtlcAbh1",
                "sort:tracknum",
                "album_id:3"
            ]),
        );
        for bad in [
            // LMS's "every work" is not an id, and nothing rides along with one.
            json!(["works", 0, 100, "work_id:-1"]),
            json!(["works", 0, 100, "work_id:1;rescan"]),
            json!(["works", 0, 100, "role_id:COMPOSER,ARTIST"]),
            json!(["works", 0, 100, "role_id:2"]),
            json!(["works", 0, 100, "sort:sql=works.id"]),
            json!(["works", 0, 100, "url:file:///srv/music"]),
            json!(["works", 0, 501]),
            json!(["works"]),
            json!(["works", 0, 100, "search:"]),
            json!(["albums", 0, 500, "work_id:-1"]),
            json!(["albums", 0, 500, "work_id:1,2"]),
            json!(["albums", 0, 500, "work_id:12", "composer_id:x"]),
            json!(["albums", 0, 500, "work_id:12", "from_search:1"]),
            json!(["titles", 0, 500, "work_id:12"]),
            json!(["titles", 0, 500, "album_id:3", "work_id:12"]),
            json!(["titles", 0, 500, "work_id:-1"]),
            // LMS's other work parameters stay shut: free text, and raw SQL for the order.
            json!(["titles", 0, 500, "work_id:12", "performance:1955"]),
            json!(["titles", 0, 500, "ignore_work_tracks:1"]),
            json!(["titles", 0, 500, "work_id:12", "sort:sql=tracks.id"]),
        ] {
            denied("", bad);
        }
        // A work is played by its track ids; LMS's own selector for it stays shut.
        denied(MINE, json!(["playlistcontrol", "cmd:load", "work_id:12"]));
        denied(
            MINE,
            json!([
                "playlistcontrol",
                "cmd:load",
                "work_id:12",
                "album_id:3",
                "performance:1955"
            ]),
        );
    }

    /// What LMS adds to a work's row for its own skins never leaves: the "favourite" URL
    /// names the work and composer in LMS's database syntax.
    #[test]
    fn a_works_answer_keeps_ids_and_names_only() {
        let raw = json!({
            "count": 1,
            "works_loop": [{
                "work_id": 2, "work": "Symphony No. 5", "composer": "A Composer", "composer_id": "7",
                "album_id": "2,3", "textkey": "A", "artwork_track_id": "ab12cd34",
                "favorites_url": "db:work.title=Symphony%20No.%205&composer.name=A%20Composer",
                "favorites_title": "A Composer: Symphony No. 5"
            }]
        });
        let out = filter_response(Kind::Plain, raw, &|_| true);
        let row = &out["works_loop"][0];
        assert_eq!(row["work_id"], 2);
        assert_eq!(row["work"], "Symphony No. 5");
        assert_eq!(row["album_id"], "2,3");
        assert_eq!(row["artwork_track_id"], "ab12cd34");
        assert!(row.get("favorites_url").is_none(), "{row}");
    }

    #[test]
    fn library_browsing_is_allowed() {
        for cmd in [
            json!(["artists", 0, 50, "tags:s", "search:abba"]),
            json!([
                "albums",
                0,
                100,
                "tags:alj",
                "sort:artistalbum",
                "artist_id:12"
            ]),
            json!(["titles", 0, 50, "album_id:7", "tags:adl", "sort:tracknum"]),
            json!([
                "titles",
                0,
                50,
                "artist_id:4",
                "role_id:COMPOSER",
                "tags:AS"
            ]),
            json!(["genres", 0, 50]),
            json!(["years", 0, 50, "hasAlbums:1"]),
            json!(["search", 0, 20, "term:blue"]),
            json!(["playlists", 0, 50]),
            json!(["playlists", "tracks", 0, 50, "playlist_id:3", "tags:al"]),
            json!(["musicfolder", 0, 50, "folder_id:9"]),
            json!(["favorites", "items", 0, 50, "item_id:b99447ab.1"]),
            json!(["apps", 0, 50]),
            json!(["radios", 0, 50]),
            json!(["players", 0, 50]),
            json!(["serverstatus", 0, 50]),
            json!(["syncgroups", "?"]),
        ] {
            assert!(ok("", cmd).player.is_empty());
        }
    }

    #[test]
    fn playback_on_permitted_players_is_allowed() {
        for cmd in [
            json!(["status", 0, 50, "tags:adlKj"]),
            json!(["status", "-", 1, "tags:adl"]),
            json!(["play"]),
            json!(["pause", "1"]),
            json!(["stop"]),
            json!(["mode", "?"]),
            json!(["time", "93.5"]),
            json!(["time", "?"]),
            json!(["mixer", "volume", "+5"]),
            json!(["mixer", "volume", 40]),
            json!(["mixer", "muting", "toggle"]),
            json!(["power", "1"]),
            json!(["sleep", "900"]),
            json!(["playlist", "index", "+1"]),
            json!(["playlist", "move", 3, 0]),
            json!(["playlist", "delete", 2]),
            json!(["playlist", "clear"]),
            json!(["playlist", "shuffle", "1"]),
            json!(["playlistcontrol", "cmd:load", "album_id:140912"]),
            json!(["playlistcontrol", "cmd:add", "track_id:1,2,3"]),
            json!([
                "playlistcontrol",
                "cmd:insert",
                "artist_id:9",
                "play_index:0"
            ]),
            json!(["sync", HOME]),
            json!(["sync", "-"]),
            json!(["favorites", "playlist", "play", "item_id:b99447ab.1"]),
            json!(["spotty", "items", 0, 50, "item_id:3.1", "menu:1"]),
            json!(["bbcsounds", "playlist", "play", "item_id:0.2"]),
        ] {
            assert_eq!(ok(MINE, cmd).player, MINE);
        }
    }

    #[test]
    fn dont_stop_the_music_is_allowed_strictly() {
        assert_eq!(ok(MINE, json!(["dontstopthemusicsetting"])).player, MINE);
        for p in [
            "PLUGIN_AUDIOMUSEAI_DSTM",
            "PLUGIN_RANDOM_TRACK",
            "X",
            "0",
            "?",
        ] {
            assert_eq!(
                ok(MINE, json!(["playerpref", DSTM_PREF, p])).player,
                MINE,
                "{p}"
            );
        }
        assert_eq!(
            ok(HOME, json!(["playerpref", DSTM_PREF, "PLUGIN_A"])).player,
            HOME
        );
        // Only for players the caller may control, and never without one.
        denied(OTHER, json!(["dontstopthemusicsetting"]));
        denied(OTHER, json!(["playerpref", DSTM_PREF, "PLUGIN_A"]));
        denied("", json!(["dontstopthemusicsetting"]));
        denied("", json!(["playerpref", DSTM_PREF, "PLUGIN_A"]));
        // Exactly these shapes.
        for cmd in [
            json!(["dontstopthemusicsetting", 0, 100]),
            json!(["dontstopthemusicsetting", "menu:1"]),
            json!(["playerpref", DSTM_PREF]),
            json!(["playerpref", DSTM_PREF, "PLUGIN_A", "x"]),
            json!(["playerpref", "plugin.dontstopthemusic:other", "1"]),
            json!([
                "playerpref",
                "plugin.dontstopthemusic:provider:x",
                "PLUGIN_A"
            ]),
            json!(["playerpref", "audiodir", "/"]),
            json!(["playerpref", "transitionType", "1"]),
            json!(["playerpref", "plugin.anywhere:token", "x"]),
            json!(["playerpref", "PLUGIN.DONTSTOPTHEMUSIC:PROVIDER", "PLUGIN_A"]),
        ] {
            denied(MINE, cmd);
        }
        // Provider tokens: strict, never text, paths or URLs.
        for p in [
            "",
            "1",
            "_PLUGIN",
            "PLUGIN A",
            "PLUGIN-A",
            "plugin.x",
            "/srv/music",
            "http://10.0.0.10/",
            "file:///etc/passwd",
            "PLUGIN;rescan",
            "PLUGIN\nX",
            "\u{0}",
            "é",
        ] {
            denied(MINE, json!(["playerpref", DSTM_PREF, p]));
        }
        denied(MINE, json!(["playerpref", DSTM_PREF, "A".repeat(65)]));
        denied(MINE, json!(["playerpref", DSTM_PREF, 5]));
    }

    #[test]
    fn volume_control_pref_only_on_the_callers_own_player() {
        for v in ["0", "1", "?"] {
            let c = ok(MINE, json!(["playerpref", VOLUME_CONTROL_PREF, v]));
            assert_eq!(c.player, MINE);
            assert_eq!(c.cmd, vec!["playerpref", VOLUME_CONTROL_PREF, v]);
            // Every role, for its own player.
            let raw = json!(["playerpref", VOLUME_CONTROL_PREF, v]);
            let raw = raw.as_array().unwrap();
            assert!(check(&Who(Role::Admin), MINE, raw, &apps()).is_ok(), "{v}");
        }
        // The same MAC in capitals is still the caller's own player (an admin here, as this
        // test caller's player permissions are exact; tests/rpc.rs covers the real ones).
        let upper = MINE.to_ascii_uppercase();
        assert!(
            check(
                &Who(Role::Admin),
                &upper,
                json!(["playerpref", VOLUME_CONTROL_PREF, "0"])
                    .as_array()
                    .unwrap(),
                &apps()
            )
            .is_ok()
        );
        // Never another player: not a permitted one, not one the caller may not control,
        // not without a player, and not even for an admin, who may control every player.
        for v in ["0", "1", "?"] {
            denied(HOME, json!(["playerpref", VOLUME_CONTROL_PREF, v]));
            denied(OTHER, json!(["playerpref", VOLUME_CONTROL_PREF, v]));
            denied("", json!(["playerpref", VOLUME_CONTROL_PREF, v]));
            for p in [HOME, OTHER] {
                let raw = json!(["playerpref", VOLUME_CONTROL_PREF, v]);
                assert!(
                    check(&Who(Role::Admin), p, raw.as_array().unwrap(), &apps()).is_err(),
                    "admin {p} {v}"
                );
            }
        }
        // Exactly these values, as strings.
        for v in [
            json!("2"),
            json!(""),
            json!("00"),
            json!("1 "),
            json!(" 1"),
            json!("-1"),
            json!("01"),
            json!("true"),
            json!("1\n"),
            json!("A".repeat(65)),
            json!(0),
            json!(1),
            json!(1.0),
            json!(true),
            json!(null),
            json!(["1"]),
            json!({"v": "1"}),
        ] {
            denied(MINE, json!(["playerpref", VOLUME_CONTROL_PREF, v]));
        }
        // Exactly this shape and this pref name.
        for cmd in [
            json!(["playerpref", VOLUME_CONTROL_PREF]),
            json!(["playerpref", VOLUME_CONTROL_PREF, "1", "x"]),
            json!(["playerpref", "digitalvolumecontrol", "1"]),
            json!(["playerpref", "DIGITALVOLUMECONTROL", "1"]),
            json!(["playerpref", "digitalVolumeControl ", "1"]),
            json!(["playerpref", "digitalVolumeControl:x", "1"]),
            json!(["playerpref", "volume", "100"]),
            json!(["playerpref", "maxVolume", "100"]),
            json!(["playerpref", "mp3StreamingMethod", "1"]),
            json!(["playerpref", "audiodir", "/srv/music"]),
            json!(["playerpref", "transitionType", "1"]),
        ] {
            denied(MINE, cmd);
        }
    }

    #[test]
    fn random_mix_has_a_fixed_grammar() {
        for cmd in [
            json!(["randomplay", "tracks"]),
            json!(["randomplay", "albums"]),
            json!(["randomplay", "contributors"]),
            json!(["randomplay", "artists"]),
            json!(["randomplay", "year"]),
            json!(["randomplay", "works"]),
            json!(["randomplay", "tracks", "genre_id:3"]),
            json!(["randomplay", "albums", "genre_id:123456"]),
            json!(["randomplay", "disable"]),
            json!(["randomplayisactive"]),
        ] {
            assert_eq!(ok(MINE, cmd.clone()).player, MINE, "{cmd}");
            assert_eq!(ok(HOME, cmd.clone()).player, HOME, "{cmd}");
        }
        // Only on players the caller may control, and never as a server query.
        denied(OTHER, json!(["randomplay", "tracks"]));
        denied("", json!(["randomplay", "tracks"]));
        denied("", json!(["randomplayisactive"]));
        for cmd in [
            json!(["randomplay"]),
            json!(["randomplay", "track"]),
            json!(["randomplay", "Tracks"]),
            // LMS greps its list of modes with the mode as a pattern.
            json!(["randomplay", ".*"]),
            json!(["randomplay", "track|year"]),
            json!(["randomplay", "tracks", "genre_id:0"]),
            json!(["randomplay", "tracks", "genre_id:03"]),
            json!(["randomplay", "tracks", "genre_id:-1"]),
            json!(["randomplay", "tracks", "genre_id:1,2"]),
            json!(["randomplay", "tracks", "genre_id:x"]),
            json!(["randomplay", "tracks", "genre_id:"]),
            json!(["randomplay", "tracks", "genre_id:1", "genre_id:2"]),
            json!(["randomplay", "tracks", "genres:Jazz"]),
            json!(["randomplay", "tracks", "genres:%2Fsrv"]),
            json!(["randomplay", "tracks", "library_id:1a2b"]),
            json!(["randomplay", "tracks", "url:file:///srv/music"]),
            json!(["randomplay", "disable", "genre_id:3"]),
            json!(["randomplay", "tracks", 3]),
            json!(["randomplayisactive", "x"]),
            json!(["randomplaychoosegenre", "Jazz", 0]),
            json!(["randomplaygenreselectall", 0]),
            json!(["randomplaychooselibrary", "1a2b"]),
            json!(["randomplaygenrelist", 0, 100]),
            json!(["randomplaylibrarylist", 0, 100]),
        ] {
            denied(MINE, cmd.clone());
            // Not for admins either: the shape itself is refused.
            let raw = cmd.as_array().unwrap().clone();
            assert!(
                check(&Who(Role::Admin), MINE, &raw, &apps()).is_err(),
                "{cmd}"
            );
        }
    }

    #[test]
    fn tracks_can_be_listed_by_id_only() {
        assert!(
            ok("", json!(["titles", 0, 50, "track_id:1,2,3", "tags:alc"]))
                .player
                .is_empty()
        );
        for bad in [
            json!(["titles", 0, 50, "track_id:x"]),
            json!(["titles", 0, 50, "track_id:1;2"]),
            json!(["titles", 0, 50, "track_id:-1"]),
            json!(["titles", 0, 50, "track_id:/srv/music/a.flac"]),
            json!(["titles", 0, 50, "track_id:1", "track_id:2"]),
        ] {
            denied("", bad);
        }
    }

    #[test]
    fn tracks_by_role_take_only_known_roles() {
        for bad in [
            json!(["titles", 0, 50, "artist_id:4", "role_id:producer"]),
            json!(["titles", 0, 50, "artist_id:4", "role_id:COMPOSER,1"]),
            json!(["titles", 0, 50, "artist_id:4", "role_id:"]),
            json!([
                "titles",
                0,
                50,
                "artist_id:4",
                "role_id:COMPOSER",
                "role_id:BAND"
            ]),
            json!(["titles", 0, 50, "role_id:COMPOSER;DROP"]),
        ] {
            denied("", bad);
        }
    }

    #[test]
    fn admin_only_plugins_dstm_providers_are_hidden_and_refused() {
        let hidden: HashSet<String> = ["audiomuseai".to_string()].into_iter().collect();
        let set = |p: &str| {
            vec![
                "playerpref".to_string(),
                DSTM_PREF.to_string(),
                p.to_string(),
            ]
        };
        assert!(chooses_hidden_dstm_provider(
            &set("PLUGIN_AUDIOMUSEAI_DSTM"),
            &hidden
        ));
        assert!(chooses_hidden_dstm_provider(
            &set("plugin_audiomuseai"),
            &hidden
        ));
        assert!(!chooses_hidden_dstm_provider(
            &set("PLUGIN_RANDOM_TRACK"),
            &hidden
        ));
        assert!(!chooses_hidden_dstm_provider(&set("0"), &hidden));
        assert!(!chooses_hidden_dstm_provider(
            &set("PLUGIN_AUDIOMUSEAI_DSTM"),
            &HashSet::new()
        ));
        // Too short a word never hides everything.
        let short: HashSet<String> = ["a".to_string()].into_iter().collect();
        assert!(!chooses_hidden_dstm_provider(&set("PLUGIN_A"), &short));
        let mut menu = json!({"count": 3, "item_loop": [
            {"text": "Disabled", "actions": {"do": {"cmd": ["playerpref", DSTM_PREF, 0]}}},
            {"text": "AudioMuse-AI", "actions": {"do": {"cmd": ["playerpref", DSTM_PREF, "PLUGIN_AUDIOMUSEAI_DSTM"]}}},
            {"text": "Random", "actions": {"do": {"cmd": ["playerpref", DSTM_PREF, "PLUGIN_RANDOM_TRACK"]}}}
        ]});
        hide_dstm_providers(&mut menu, &hidden);
        assert_eq!(menu["count"], 2);
        assert!(!menu.to_string().contains("AUDIOMUSE"));
        assert!(menu.to_string().contains("PLUGIN_RANDOM_TRACK"));
    }

    #[test]
    fn dangerous_commands_are_denied() {
        for cmd in [
            json!(["readdirectory", 0, 100, "folder:/etc"]),
            json!(["pref", "audiodir", "/"]),
            json!(["pref", "audiodir", "?"]),
            json!(["playerpref", "volume", "100"]),
            json!(["restartserver"]),
            json!(["stopserver"]),
            json!(["wipecache"]),
            json!(["debug", "server", "DEBUG"]),
            json!(["logging", "group:everything"]),
            json!(["getstring", "SETUP_AUDIODIR"]),
            json!(["setsncredentials", "x", "y"]),
            json!(["button", "power"]),
            json!(["display", "a", "b"]),
            json!(["rescan"]),
            json!(["nonexistent"]),
        ] {
            denied("", cmd.clone());
            denied(MINE, cmd);
        }
    }

    #[test]
    fn urls_and_paths_are_refused_everywhere() {
        for cmd in [
            json!(["playlist", "play", "file:///etc/passwd"]),
            json!(["playlist", "add", "http://evil.example/x.mp3"]),
            json!(["playlist", "insert", "/srv/music/a.flac"]),
            json!(["playlist", "load", "file:///x"]),
            json!(["playlist", "save", "name"]),
            json!(["playlistcontrol", "cmd:load", "url:file:///etc/passwd"]),
            json!(["playlistcontrol", "cmd:load", "playlist_name:x"]),
            json!(["playlistcontrol", "cmd:load", "album_id:1", "url:file:///x"]),
            json!(["playlistcontrol", "cmd:load"]),
            json!(["playlistcontrol", "cmd:load", "album_id:1", "artist_id:2"]),
            json!(["playlistcontrol", "cmd:play", "album_id:1"]),
            json!(["playlistcontrol", "cmd:load", "album_id:../1"]),
            json!(["favorites", "playlist", "play", "url:file:///x"]),
            json!(["spotty", "playlist", "play", "url:http://x"]),
            json!(["spotty", "playlist", "play"]),
        ] {
            denied(MINE, cmd);
        }
    }

    #[test]
    fn players_the_caller_cannot_control_are_refused() {
        denied(OTHER, json!(["play"]));
        denied(OTHER, json!(["status", 0, 10]));
        denied(MINE, json!(["sync", OTHER]));
        denied(MINE, json!(["sync", MINE]));
        // The same player in another case is still itself (pentest 2026-10).
        denied(MINE, json!(["sync", MINE.to_uppercase()]));
        denied("not-a-mac", json!(["play"]));
        denied("", json!(["play"]));
        // Admins may control any player.
        let raw = json!(["play"]).as_array().unwrap().clone();
        assert!(check(&Who(Role::Admin), OTHER, &raw, &apps()).is_ok());
    }

    /// The sleep timer (Wave 1): whole seconds, or `?`, on a player the caller may control;
    /// "sleep all" is one command per player, each checked on its own.
    #[test]
    fn sleep_takes_whole_seconds_on_permitted_players_only() {
        ok(MINE, json!(["sleep", 1800]));
        ok(MINE, json!(["sleep", "0"]));
        ok(MINE, json!(["sleep", "?"]));
        ok(HOME, json!(["sleep", 86400]));
        for cmd in [
            json!(["sleep"]),
            json!(["sleep", "-5"]),
            json!(["sleep", "1.5"]),
            json!(["sleep", "1e3"]),
            json!(["sleep", "abc"]),
            json!(["sleep", ""]),
            json!(["sleep", " 900"]),
            json!(["sleep", "900", "x"]),
            json!(["sleep", "9999999999999"]),
            json!(["sleep", "900;rescan"]),
            json!(["sleep", json!({"a": 1})]),
        ] {
            denied(MINE, cmd);
        }
        denied(OTHER, json!(["sleep", 900]));
        denied("", json!(["sleep", 900]));
        // The status asked for with the timer's queue read (durations and albums only).
        ok(MINE, json!(["status", "-", 2, "tags:aAlcdeJKjNoqrsTIyx"]));
        ok(MINE, json!(["status", 4, 500, "tags:de"]));
        denied(OTHER, json!(["status", 4, 500, "tags:de"]));
    }

    /// Transfer (docs/PROTOCOL.md) uses only the existing allow-list: every step passes
    /// between two players the caller may control, and fails as soon as either one is not.
    #[test]
    fn transfer_recipe_needs_both_players() {
        // Recipe 1: group, then leave.
        ok(HOME, json!(["power", "1"]));
        ok(MINE, json!(["sync", HOME]));
        ok(HOME, json!(["status", "-", 1, "tags:aAlcdeJKjNoqrsTIyx"]));
        ok(MINE, json!(["sync", "-"]));
        ok(MINE, json!(["stop"]));
        ok(HOME, json!(["pause", "0"]));
        ok(HOME, json!(["play"]));
        // Recipe 2: copy the list.
        ok(MINE, json!(["status", 0, 500, "tags:alcdJKj"]));
        ok(HOME, json!(["playlist", "shuffle", "0"]));
        ok(HOME, json!(["playlist", "repeat", "2"]));
        ok(
            HOME,
            json!([
                "playlistcontrol",
                "cmd:load",
                "track_id:11,12,13",
                "play_index:1"
            ]),
        );
        ok(
            HOME,
            json!(["playlistcontrol", "cmd:add", "track_id:14,15"]),
        );
        ok(HOME, json!(["playlist", "index", "40"]));
        ok(HOME, json!(["time", "83"]));

        // A target (or source) the caller may not control: refused at every step.
        denied(MINE, json!(["sync", OTHER]));
        denied(OTHER, json!(["sync", MINE]));
        denied(OTHER, json!(["power", "1"]));
        denied(OTHER, json!(["sync", "-"]));
        denied(
            OTHER,
            json!([
                "playlistcontrol",
                "cmd:load",
                "track_id:11,12",
                "play_index:1"
            ]),
        );
        // Only well-formed id lists within the limit; never URLs or remote items.
        let long = (0..30)
            .map(|i| (9_000_000 + i).to_string())
            .collect::<Vec<_>>();
        denied(
            HOME,
            json!([
                "playlistcontrol",
                "cmd:add",
                format!("track_id:{}", long.join(","))
            ]),
        );
        for bad in [
            "track_id:-108699300821096",
            "track_id:1,,2",
            "track_id:1,2,",
            "track_id:1;2",
            "track_id:http://radio.example.com/stream",
        ] {
            denied(HOME, json!(["playlistcontrol", "cmd:load", bad]));
        }
        denied(
            HOME,
            json!(["playlistcontrol", "cmd:load", "track_id:1", "play_index:-1"]),
        );
        denied(
            HOME,
            json!([
                "playlistcontrol",
                "cmd:load",
                "track_id:1",
                "play_index:1",
                "play_index:2"
            ]),
        );
    }

    #[test]
    fn admin_only_plugins_are_hidden_everywhere_they_appear() {
        let hidden: HashSet<String> = ["someplugin".to_string(), "spotty".into()].into();
        let mut apps = json!({"count": 2, "appss_loop": [{"cmd": "spotty", "name": "Spotty"}, {"cmd": "qobuz", "name": "Qobuz"}]});
        hide_plugins(&mut apps, &hidden);
        assert_eq!(
            apps,
            json!({"count": 1, "appss_loop": [{"cmd": "qobuz", "name": "Qobuz"}]})
        );
        let mut menu = home_menu_fixture();
        let before = menu["item_loop"].as_array().unwrap().len();
        hide_plugins(&mut menu, &hidden);
        let after = menu["item_loop"].as_array().unwrap();
        assert_eq!(
            after.len(),
            before - 4,
            "the plugin entry and every someplugin action"
        );
        assert!(!menu.to_string().contains("someplugin"));
        // Context menus: a plugin's item among the library's own.
        let mut info = json!({"count": 2, "item_loop": [
            {"text": "Similar", "actions": {"go": {"cmd": ["someplugin", "similar"], "params": {"track_id": "1"}}}},
            {"text": "Album", "actions": {"go": {"cmd": ["albuminfo", "items"], "params": {"album_id": "2"}}}}
        ]});
        hide_plugins(&mut info, &hidden);
        assert_eq!(info["count"], 1);
        assert_eq!(info["item_loop"][0]["text"], "Album");
        // Nothing hidden: untouched; odd shapes never panic.
        let mut same = home_menu_fixture();
        hide_plugins(&mut same, &HashSet::new());
        assert_eq!(same, home_menu_fixture());
        for mut v in [
            json!(null),
            json!([]),
            json!({"item_loop": 5}),
            json!({"item_loop": [1, {"actions": {"go": 3}}, {"cmd": 7}]}),
        ] {
            hide_plugins(&mut v, &hidden);
        }
        assert!(
            core_command("browselibrary")
                && core_command("favorites")
                && !core_command("audiomuseai")
        );
    }

    #[test]
    fn the_home_menu_is_read_only_and_player_scoped() {
        assert_eq!(
            ok(MINE, json!(["menu", 0, 500, "direct:1"])).kind,
            Kind::HomeMenu
        );
        assert_eq!(ok(MINE, json!(["menu", 0, 100])).kind, Kind::HomeMenu);
        denied(OTHER, json!(["menu", 0, 500, "direct:1"]));
        denied("", json!(["menu", 0, 500]));
        denied(MINE, json!(["menu", 0, 500, "direct:0"]));
        denied(MINE, json!(["menu", 0, 500, "item_id:1"]));
        denied(MINE, json!(["menu", "status", 0, 10]));
        denied(MINE, json!(["menu", 0, 100000]));
        denied(MINE, json!(["menu"]));
    }

    /// A home menu like LMS's: library entries, plugin entries in several nodes, a node with
    /// children (Random Mix), and settings and power entries that must never reach a device.
    fn home_menu_fixture() -> Value {
        json!({"count": 14, "item_loop": [
            {"id": "myMusic", "node": "home", "text": "My Music"},
            {"id": "favorites", "node": "home", "actions": {"go": {"cmd": ["favorites", "items"]}}},
            {"id": "playerpower", "node": "home", "actions": {"do": {"cmd": ["power", "0"]}}},
            {"id": "globalSearch", "node": "home", "actions": {"go": {"cmd": ["globalsearch", "items"]}}},
            {"id": "myMusicAlbums", "node": "myMusic", "actions": {"go": {"cmd": ["browselibrary", "items"], "params": {"mode": "albums"}}}},
            {"id": "pluginSomePlugin", "node": "myMusic", "text": "Some Plugin", "actions": {"go": {"cmd": ["someplugin", "menu"], "player": 0}}},
            {"id": "randomplay", "node": "myMusic", "isANode": 1, "text": "Random Mix"},
            {"id": "randomtracks", "node": "randomplay", "nextWindow": "nowPlaying", "actions": {"go": {"cmd": ["randomplay", "tracks"]}}},
            {"id": "opmlsomeradio", "node": "radios", "actions": {"go": {"cmd": ["someradio", "items"], "params": {"menu": "someradio"}}}},
            {"id": "opmlsomeapp", "node": "", "actions": {"go": {"cmd": ["someapp", "items"], "params": {"menu": "someapp"}}}},
            {"id": "settingsAudio", "node": "settings", "text": "Audio"},
            {"id": "settingsXfade", "node": "settingsAudio", "actions": {"go": {"cmd": ["crossfadesettings"]}}},
            {"id": "settingsRescan", "node": "advancedSettings", "actions": {"go": {"cmd": ["rescanplugin", "menu"]}}},
            {"id": "sneaky", "node": "settingsAudio", "actions": {"go": {"cmd": ["someplugin", "wipe"]}}},
            {"id": "orphan", "node": "nowhere", "actions": {"go": {"cmd": ["someplugin", "orphan"]}}},
            {"id": "lanlink", "node": "myMusic", "actions": {"go": {"cmd": ["someplugin", "items"], "params": {"url": "http://10.0.0.10/x"}}}}
        ]})
    }

    #[test]
    fn the_home_menu_keeps_only_library_and_plugin_entries() {
        let out = filter_response(Kind::HomeMenu, home_menu_fixture(), &|_| true);
        let ids: Vec<&str> = out["item_loop"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            [
                "pluginSomePlugin",
                "randomplay",
                "randomtracks",
                "opmlsomeradio",
                "opmlsomeapp",
                "lanlink"
            ]
        );
        assert_eq!(out["count"], 6);
        // The LAN URL's action is removed whole, so it can't be learned.
        assert!(
            out["item_loop"][5]
                .get("actions")
                .is_none_or(|a| a.get("go").is_none())
        );
        // Nothing from settings, power or search is offered, so none of it can be learned.
        let learned = crate::menu_actions::learn(&out);
        let cmds: Vec<String> = learned.iter().map(|a| a.cmd.join(" ")).collect();
        for never in [
            "power 0",
            "crossfadesettings",
            "rescanplugin menu",
            "someplugin wipe",
            "someplugin orphan",
            "globalsearch items",
            "browselibrary items",
        ] {
            assert!(
                !cmds.iter().any(|c| c == never),
                "{never} learned: {cmds:?}"
            );
        }
        assert!(cmds.iter().any(|c| c == "someplugin menu"));
        assert!(cmds.iter().any(|c| c == "randomplay tracks"));
        // Other responses are untouched by this filter.
        let plain = filter_response(Kind::Plain, home_menu_fixture(), &|_| true);
        assert_eq!(plain["item_loop"].as_array().unwrap().len(), 16);
    }

    #[test]
    fn hostile_home_menus_never_panic() {
        for v in [
            json!({"item_loop": "x"}),
            json!({"item_loop": [1, null, [], {"id": 5, "node": []}]}),
            json!({"item_loop": [{"id": "a", "node": "b"}, {"id": "b", "node": "a"}]}),
            json!([]),
            json!(null),
        ] {
            let _ = filter_response(Kind::HomeMenu, v, &|_| true);
        }
        // A cycle not attached to a root is dropped.
        let out = filter_response(
            Kind::HomeMenu,
            json!({"item_loop": [{"id": "a", "node": "b"}, {"id": "b", "node": "a"}]}),
            &|_| true,
        );
        assert_eq!(out["item_loop"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn server_queries_reject_a_player() {
        denied(MINE, json!(["albums", 0, 10]));
        denied(MINE, json!(["serverstatus", 0, 10]));
    }

    #[test]
    fn parameters_are_validated() {
        for cmd in [
            json!(["albums", 0, 10, "tags:al", "tags:al"]),
            json!(["albums", 0, 10, "unknown:1"]),
            json!(["albums", 0, 10, "sort:'; DROP TABLE"]),
            json!(["albums", 0, 10, "artist_id:abc"]),
            json!(["albums", 0, 10, "tags:a l"]),
            json!(["albums", 0, 10, "positional"]),
            json!(["albums", 0, 501]),
            json!(["albums", "x", 10]),
            json!(["albums"]),
            json!(["artists", 0, 10, "search:\n"]),
            json!(["titles", 0, 10, "search:".to_string() + &"a".repeat(300)]),
            json!(["albums", 0, 10, {"a": 1}]),
            json!(["albums", 0, 10, [1]]),
            json!(["albums", 0, 10, null]),
            json!(["albums", 0, -1]),
            json!(["albums", 0, 1e300]),
        ] {
            denied("", cmd);
        }
        denied(MINE, json!(["time", "abc"]));
        denied(MINE, json!(["mixer", "volume", "1e9"]));
        denied(MINE, json!(["mixer", "treble", "3"]));
        denied(MINE, json!(["status", 0, 10, "subscribe:30"]));
        denied(MINE, json!(["pause", "2"]));
        denied(MINE, json!(["play", "extra"]));
        let long: Vec<Value> = (0..20).map(|_| json!("x")).collect();
        assert!(check(&Who(Role::Listener), "", &long, &apps()).is_err());
        assert!(check(&Who(Role::Listener), "", &[], &apps()).is_err());
    }

    #[test]
    fn rescan_is_admin_only() {
        denied("", json!(["rescan"]));
        let raw = json!(["rescan"]).as_array().unwrap().clone();
        assert!(check(&Who(Role::Admin), "", &raw, &apps()).is_ok());
        let raw = json!(["rescan", "playlists"]).as_array().unwrap().clone();
        assert!(check(&Who(Role::Admin), "", &raw, &apps()).is_err());
    }

    #[test]
    fn saved_playlists_can_be_edited_by_id() {
        for cmd in [
            json!(["playlists", "new", "name:Road trip"]),
            json!(["playlists", "rename", "playlist_id:3", "newname:Drive"]),
            json!(["playlists", "delete", "playlist_id:3"]),
            json!([
                "playlists",
                "edit",
                "playlist_id:3",
                "cmd:add",
                "track_id:9"
            ]),
            json!([
                "playlists",
                "edit",
                "playlist_id:3",
                "cmd:move",
                "index:1",
                "toindex:0"
            ]),
        ] {
            admin_ok(cmd);
        }
        admin_denied(json!(["playlists", "new"]));
        admin_denied(json!([
            "playlists",
            "edit",
            "playlist_id:3",
            "cmd:add",
            "url:file:///x"
        ]));
        admin_denied(json!(["playlists", "edit", "cmd:delete"]));
    }

    /// Names given to `playlists new|rename` follow the same rules as saving the queue
    /// (review low: `a/../../b` passed here while the save refused it).
    #[test]
    fn playlist_names_follow_the_queue_save_rules() {
        for bad in [
            "a/../../b",
            "../x",
            "a\\b",
            "..",
            ".hidden",
            "trailing.",
            "CON",
            "nul.txt",
            "a:b",
            "a*b",
            "a\u{202e}b",
            "file:///srv/music/x",
        ] {
            admin_denied(json!(["playlists", "new", format!("name:{bad}")]));
            admin_denied(json!([
                "playlists",
                "rename",
                "playlist_id:3",
                format!("newname:{bad}")
            ]));
        }
        admin_denied(json!([
            "playlists",
            "new",
            format!("name:{}", "x".repeat(101))
        ]));
        admin_ok(json!(["playlists", "new", "name:AC-DC live (1991)"]));
        admin_ok(json!([
            "playlists",
            "rename",
            "playlist_id:3",
            "newname:Été"
        ]));
    }

    #[test]
    fn unknown_apps_are_not_callable() {
        denied(MINE, json!(["evilapp", "items", 0, 10]));
        // The plugin's management commands are never reachable, even if a menu named them.
        let mut with_anywhere = apps();
        with_anywhere.insert("anywhere".into());
        for cmd in [
            json!(["anywhere", "users"]),
            json!(["anywhere", "user_create", "username:x"]),
        ] {
            let raw = cmd.as_array().unwrap().clone();
            assert!(check(&Who(Role::Admin), "", &raw, &with_anywhere).is_err());
            assert!(check(&Who(Role::Admin), MINE, &raw, &with_anywhere).is_err());
        }
        denied("", json!(["evilapp", "items", 0, 10]));
    }

    #[test]
    fn learned_apps_exclude_core_commands() {
        let menu = json!({
            "appss_loop": [
                {"cmd": "spotty"}, {"cmd": "readdirectory"}, {"cmd": "pref"},
                {"cmd": "Bad Name"}, {"cmd": "../x"}, {"cmd": ""}, {"cmd": "anywhere"}
            ],
            "radioss_loop": [{"cmd": "bbcsounds"}]
        });
        assert_eq!(learn_apps(&menu), vec!["spotty", "bbcsounds"]);
    }

    #[test]
    fn responses_lose_addresses_paths_and_unpermitted_players() {
        let raw = json!({
            "version": "9.1.1", "uuid": "secret-uuid", "ip": "10.0.0.10", "httpport": "9000",
            "player count": 3, "other player count": 2,
            "players_loop": [
                {"playerid": MINE, "name": "Mine", "ip": "10.0.0.20:4000"},
                {"playerid": OTHER, "name": "Theirs", "ip": "10.0.0.21:4000"},
                {"playerid": HOME, "name": "Home", "ip": "10.0.0.22:4000"}
            ]
        });
        let may = |p: &str| p == MINE || p == HOME;
        let out = filter_response(Kind::PlayerList, raw, &may);
        let s = out.to_string();
        for leaked in ["10.0.0.", "secret-uuid", "9000", "Theirs", "other player"] {
            assert!(!s.contains(leaked), "{leaked} leaked: {s}");
        }
        assert_eq!(out["player count"], 2);
        assert_eq!(out["players_loop"].as_array().unwrap().len(), 2);

        let tracks =
            json!({"titles_loop": [{"id": 1, "url": "file:///srv/music/a.flac", "title": "A"}]});
        let out = filter_response(Kind::Plain, tracks, &may);
        assert!(!out.to_string().contains("file://"));
        assert_eq!(out["titles_loop"][0]["title"], "A");
    }

    #[test]
    fn sensitive_values_are_recognised() {
        for yes in [
            "file:///srv/a.flac",
            " FILE:/x",
            "http://10.1.2.3/x",
            "https://192.168.250.7:9000",
            "http://172.20.0.1/",
            "http://127.0.0.1:9000/",
            "http://169.254.1.1/",
            "http://[::1]:9000/",
            "http://[fd12::1]/",
            "http://[fe80::1]/",
            "http://[::ffff:10.0.0.1]/",
            "http://localhost/",
            "http://user:pw@10.0.0.1/",
            "rtsp://cam.lan/stream",
            "http://nas.home.arpa/x",
            "ws://player.local:80",
        ] {
            assert!(sensitive_value(yes), "{yes}");
        }
        for no in [
            "https://images.example.com/a.jpg",
            "http://8.8.8.8/x",
            "http://172.32.0.1/",
            "/imageproxy/x/image.png",
            "html/images/cover.png",
            "Local Hero",
            "spotify:track:1",
            "https://[2001:db8::1]/",
            "http://example.com/file:/x",
        ] {
            assert!(!sensitive_value(no), "{no}");
        }
    }

    /// Regression: `playlists` returned `favorites_url: file:///…`, leaking the server's
    /// filesystem layout. Local paths and LAN URLs must go whatever key LMS puts them under.
    #[test]
    fn local_paths_and_lan_urls_never_leak_under_any_key() {
        let raw = json!({
            "playlists_loop": [
                {"id": 7, "playlist": "Gym", "favorites_url": "file:///srv/music/Playlists/Gym.m3u"},
                {"id": 8, "playlist": "Road", "some_new_key": "FILE:///srv/x.m3u",
                 "stream": "http://10.0.0.10:9000/stream.mp3?player=x",
                 "lan6": "http://[fd00::10]:9000/x", "loop": "http://127.0.0.1:9000/y",
                 "mdns": "http://lms.local:9000/z", "home": "https://music.example.lan/x"}
            ],
            "list": ["file:///etc/passwd", "kept"]
        });
        let out = filter_response(Kind::Plain, raw, &|_| true);
        let s = out.to_string();
        for leaked in [
            "file:",
            "FILE:",
            "/srv/",
            "10.0.0.10",
            "fd00::",
            "127.0.0.1",
            "lms.local",
            ".lan/",
        ] {
            assert!(
                !s.to_lowercase().contains(&leaked.to_lowercase()),
                "{leaked} leaked: {s}"
            );
        }
        // Everything else survives, including public artwork URLs clients need.
        assert_eq!(out["playlists_loop"][0]["playlist"], "Gym");
        assert_eq!(out["playlists_loop"][1]["id"], 8);
        assert_eq!(out["list"], json!(["", "kept"]));
        let art = json!({"artwork_url": "https://images.example.com/a.jpg", "icon": "/imageproxy/x/image.png",
                         "image": "html/images/cover.png"});
        assert_eq!(filter_response(Kind::Plain, art.clone(), &|_| true), art);
    }

    /// The clients read the player's Volume Control setting from `status`.
    #[test]
    fn status_keeps_digital_volume_control() {
        for v in [0, 1] {
            let raw = json!({"mode": "play", "mixer volume": 100, "digital_volume_control": v,
                             "player_name": "Kitchen"});
            let out = filter_response(Kind::Plain, raw.clone(), &|_| true);
            assert_eq!(out["digital_volume_control"], json!(v));
            assert_eq!(out, raw);
        }
    }

    /// Regression: track info menus carry lines such as `Location: /srv/music/…` and
    /// `URL: http://10.0.0.10:…`, which passed because only values *starting* with a URL
    /// were recognised.
    #[test]
    fn paths_and_lan_urls_inside_text_are_recognised() {
        for yes in [
            "Location: /srv/music/a.flac",
            "URL: http://10.0.0.10:8200/x",
            "Stream from http://lms.example.lan:9000/stream.mp3",
            "Path=/home/someone/Music/x",
            "(/mnt/media/x.flac)",
            "/srv/music",
            "Folder: C:\\Music\\a.flac",
            "D:\\x",
            "\\\\nas\\share\\a.flac",
            "Link: file:///srv/x",
            "Cover: /imageproxy/http%3A%2F%2F10.0.0.1%2Fx/image.png",
        ] {
            assert!(sensitive_value(yes), "{yes}");
        }
        for no in [
            "AC/DC",
            "Live 1990/91",
            "Song / Other",
            "Rock/Pop / Indie",
            "Profile: Example",
            "Back in Black (AC/DC)",
            "1/2",
            "/",
            "/single",
            "/imageproxy/https%3A%2F%2Fcdn.example.com%2Fa.jpg/image.png",
            "/music/2109213/cover_150x150_o",
            "/music/current/cover.jpg?player=aa:bb:cc:dd:ee:ff",
            "/plugins/Spotty/html/images/icon.png",
            "/plugins/cache/icons/radio.png",
            "/html/images/favorites.png",
            "URL: https://music.example.com/x",
            "Mac:\\ not a drive",
        ] {
            assert!(!sensitive_value(no), "{no}");
        }
    }

    #[test]
    fn menu_items_with_paths_or_lan_urls_are_dropped_whole() {
        let raw = json!({"count": 5, "item_loop": [
            {"text": "Title: Back in Black", "style": "itemNoAction"},
            {"text": "Location: /srv/music/AC_DC/a.flac", "style": "itemNoAction"},
            {"text": "URL: http://10.0.0.10:8200/x", "style": "itemNoAction"},
            {"text": "Artist: AC/DC", "actions": {"go": {"cmd": ["artistinfo", "items"]}}},
            {"text": "Year: 1990/91"}
        ]});
        let out = filter_response(Kind::Plain, raw, &|_| true);
        let s = out.to_string();
        for leaked in ["/srv/", "10.0.0.10", "Location", "URL:"] {
            assert!(!s.contains(leaked), "{leaked} leaked: {s}");
        }
        let texts: Vec<&str> = out["item_loop"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["text"].as_str().unwrap())
            .collect();
        assert_eq!(
            texts,
            vec!["Title: Back in Black", "Artist: AC/DC", "Year: 1990/91"]
        );
        // Outside menus the value alone goes, as before.
        let out = filter_response(
            Kind::Plain,
            json!({"comment": "ripped to /srv/music/x", "title": "Live 1990/91"}),
            &|_| true,
        );
        assert_eq!(out, json!({"title": "Live 1990/91"}));
    }

    /// Regression: sync information named players the caller may not control.
    #[test]
    fn sync_information_shows_only_permitted_players() {
        let may = |p: &str| p == MINE || p == HOME;
        let groups = json!({"syncgroups_loop": [
            {"sync_members": format!("{MINE},{OTHER},{HOME}"), "sync_member_names": "Mine,Theirs,Home"},
            {"sync_members": format!("{OTHER},aa:bb:cc:dd:ee:77"), "sync_member_names": "Theirs,Secret"},
            {"sync_members": format!("{MINE},{OTHER}"), "sync_member_names": "Mine,Odd,Extra"}
        ]});
        let out = filter_response(Kind::Plain, groups, &may);
        assert_eq!(
            out,
            json!({"syncgroups_loop": [
                {"sync_members": format!("{MINE},{HOME}"), "sync_member_names": "Mine,Home"},
                {"sync_members": MINE}
            ]})
        );
        let s = out.to_string();
        assert!(!s.contains(OTHER) && !s.contains("Theirs") && !s.contains("Secret"));

        let sync = filter_response(
            Kind::Plain,
            json!({"_sync": format!("{OTHER},{HOME}")}),
            &may,
        );
        assert_eq!(sync, json!({"_sync": HOME}));
        let sync = filter_response(Kind::Plain, json!({"_sync": OTHER}), &may);
        assert_eq!(sync, json!({"_sync": "-"}));

        let status = json!({"mode": "play", "sync_master": OTHER,
            "sync_slaves": format!("{MINE},{OTHER}"), "sync_members": OTHER,
            "sync_member_names": "Theirs"});
        let out = filter_response(Kind::Plain, status, &may);
        assert_eq!(out, json!({"mode": "play", "sync_slaves": MINE}));
    }

    /// Regression (M2): URLs typed into free text may name no port but 80 or 443, and their
    /// hosts are extracted (decoded, without port or brackets) for resolving.
    #[test]
    fn typed_urls_take_standard_ports_only() {
        for yes in [
            "in our time",
            "AC/DC",
            "10:30 news",
            "https://cdn.example.com/feed.xml",
            "http://cdn.example.com:80/x",
            "https://cdn.example.com:443/x",
            "see https://cdn.example.com:443.",
            "http://user:secret@cdn.example.com/x",
            "http://[2001:db8::1]/x",
            "http://[2001:db8::1]:443/x",
            "ratio 1:2 http://cdn.example.com/",
        ] {
            assert!(typed_text_ok(yes), "{yes}");
        }
        for no in [
            "http://cdn.example.com:9000/",
            "HTTPS://cdn.example.com:9090",
            "http://user@cdn.example.com:8080/",
            "http://cdn.example.com:0080/",
            "http://cdn.example.com:80x/",
            "http://[2001:db8::1]:9000/",
            "http://[2001:db8::1/",
            "a http://cdn.example.com/ and http://cdn.example.com:3483/",
        ] {
            assert!(!typed_text_ok(no), "{no}");
            assert!(text_ok(no), "only the port is wrong: {no}");
        }
        assert_eq!(
            web_url_hosts("a HTTP://u:p@CDN.example.com:443/x, b https://[2001:db8::1]:80/ c"),
            vec!["CDN.example.com".to_string(), "2001:db8::1".to_string()]
        );
        assert_eq!(
            web_url_hosts("http://loop%2eexample.com/ ftp://x.example.com/"),
            vec!["loop.example.com".to_string()]
        );
        assert!(web_url_hosts("no links here, 10:30").is_empty());
    }

    #[test]
    fn text_scanning_never_panics_on_arbitrary_text() {
        let mut x: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let atoms = [
            "/",
            "//",
            ":",
            "://",
            "http",
            "file:",
            "é",
            "ü/",
            "\\",
            "C:",
            "[",
            "]",
            "@",
            "%",
            "%3A%2F%2F",
            "imageproxy/",
            "10.0.0.1",
            " ",
            "a",
            "€://",
            ".lan",
            "?",
            "(",
        ];
        for _ in 0..50_000 {
            let n = (next() % 10) as usize;
            let s: String = (0..n)
                .map(|_| atoms[(next() % atoms.len() as u64) as usize])
                .collect();
            let _ = sensitive_value(&s);
            let _ = typed_text_ok(&s);
            let _ = web_url_hosts(&s);
            let _ = filter_response(
                Kind::Plain,
                json!({"item_loop": [{"text": s.clone()}], "sync_members": s.clone(),
                       "sync_member_names": s.clone(), "_sync": s}),
                &|_| false,
            );
        }
    }

    #[test]
    fn arbitrary_input_never_panics() {
        // Deterministic pseudo-random argument lists.
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let words = [
            "albums",
            "status",
            "playlist",
            "play",
            "mixer",
            "volume",
            "sync",
            "playlists",
            "edit",
            "playlistcontrol",
            "cmd:load",
            "album_id:1",
            "tags:al",
            "spotty",
            "items",
            "0",
            "10",
            "-",
            "?",
            "url:file:///x",
            ":",
            "",
            "a:b:c",
            "item_id:x",
            "favorites",
            "rescan",
            MINE,
            // Admin-only and never-allowed words, so the admin role is explored too.
            "new",
            "rename",
            "delete",
            "full",
            "playlist_id:1",
            "title:x",
            "pref",
            "readdirectory",
            "restartserver",
            "anywhere",
            "playerpref",
            "digitalVolumeControl",
            "1",
            "menu",
            "direct:1",
            "serverstatus",
            "players",
            "file:///srv/x",
            "search:http://10.0.0.1/x",
            "term:/srv/music",
        ];
        // Never runnable, whoever asks.
        let never = [
            "pref",
            "readdirectory",
            "restartserver",
            "stopserver",
            "wipecache",
            "anywhere",
            "client",
            "listen",
            "subscribe",
        ];
        for _ in 0..40_000 {
            let n = (next() % 8) as usize;
            let raw: Vec<Value> = (0..n)
                .map(|_| json!(words[(next() % words.len() as u64) as usize]))
                .collect();
            let player = [MINE, OTHER, "", "zz"][(next() % 4) as usize];
            for role in [Role::Listener, Role::Admin] {
                let Ok(c) = check(&Who(role), player, &raw, &apps()) else {
                    continue;
                };
                // Whatever passes keeps the policy's promises, for either role.
                assert!(!never.contains(&c.cmd[0].as_str()), "{role:?} {raw:?}");
                assert!(
                    !c.cmd.iter().any(|a| sensitive_value(a)),
                    "{role:?} {raw:?}"
                );
                assert!(c.cmd.len() <= MAX_ARGS, "{role:?} {raw:?}");
                if !c.player.is_empty() {
                    assert!(is_player_id(&c.player), "{role:?} {raw:?}");
                    assert!(Who(role).may_control(&c.player), "{role:?} {raw:?}");
                }
                if role == Role::Listener {
                    assert!(
                        !matches!(c.cmd[0].as_str(), "rescan")
                            && !(c.cmd[0] == "playlists"
                                && matches!(
                                    c.cmd.get(1).map(String::as_str),
                                    Some("new" | "rename" | "delete" | "edit")
                                )),
                        "an admin-only command passed for a listener: {raw:?}"
                    );
                }
            }
        }
    }

    /// Each allow-listed command's answer is filtered as its command word says, which is
    /// also how a learned menu action's answer is filtered (review low).
    #[test]
    fn answers_are_filtered_by_their_command_word_whichever_way_it_came() {
        for (cmd, player, kind) in [
            (json!(["serverstatus", 0, 10]), "", Kind::PlayerList),
            (json!(["players", 0, 10]), "", Kind::PlayerList),
            (json!(["apps", 0, 10]), "", Kind::AppMenu),
            (json!(["radios", 0, 10]), "", Kind::AppMenu),
            (json!(["menu", 0, 10]), MINE, Kind::HomeMenu),
            (json!(["albums", 0, 10]), "", Kind::Plain),
            (json!(["status", 0, 10]), MINE, Kind::Plain),
            (json!(["syncgroups", "?"]), "", Kind::Plain),
        ] {
            let c = ok(player, cmd.clone());
            assert_eq!(c.kind, kind, "{cmd}");
            assert_eq!(response_kind(&c.cmd[0]), kind, "{cmd}");
        }
        assert_eq!(response_kind("someplugin"), Kind::Plain);
    }

    /// The scanners as they were before review M3 (quadratic, but correct): the reference
    /// the linear ones must agree with.
    fn reference_has_abs_path(s: &str) -> bool {
        fn web_path(p: &str) -> bool {
            let p = p.split(['?', '#']).next().unwrap_or("");
            let seg: Vec<&str> = p.split('/').collect();
            match seg.as_slice() {
                ["imageproxy", ..] | ["html", ..] => true,
                ["plugins", "cache", "icons", ..] | ["plugins", _, "html", ..] => true,
                ["music", id, _] => {
                    *id == "current"
                        || (!id.is_empty()
                            && id.len() <= 16
                            && id.bytes().all(|b| b.is_ascii_hexdigit()))
                }
                _ => false,
            }
        }
        let b = s.as_bytes();
        s.match_indices('/').any(|(i, _)| {
            if !starts_token(i.checked_sub(1).map(|j| b[j])) {
                return false;
            }
            let token = &s[i + 1..];
            let token = &token[..token.find(char::is_whitespace).unwrap_or(token.len())];
            let Some((first, rest)) = token.split_once('/') else {
                return false;
            };
            !first.is_empty() && !rest.is_empty() && !web_path(token)
        })
    }

    /// The linear path scanner (review M3) gives exactly the answers the old one gave, on
    /// arbitrary text made of the pieces that matter to it.
    #[test]
    fn the_linear_path_scanner_agrees_with_the_old_one() {
        let mut x: u64 = 0x0bad_5eed_1234_5678;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let atoms = [
            "/",
            "//",
            "=",
            "(",
            " ",
            "\t",
            "\u{a0}",
            "a",
            "AC",
            "music",
            "current",
            "1f",
            "12345678901234567",
            "imageproxy",
            "html",
            "plugins",
            "cache",
            "icons",
            "?",
            "#",
            ":",
            ",",
            "é",
            "srv",
            "x.flac",
            "\u{2003}",
        ];
        for _ in 0..100_000 {
            let n = (next() % 14) as usize;
            let s: String = (0..n)
                .map(|_| atoms[(next() % atoms.len() as u64) as usize])
                .collect();
            assert_eq!(has_abs_path(&s), reference_has_abs_path(&s), "{s:?}");
        }
        for s in [
            "/srv/music",
            "Location: /srv/music/a.flac",
            "/music/2109213/cover_150x150_o",
            "/music/current/cover.jpg?player=aa:bb:cc:dd:ee:ff",
            "/music/1/2/3",
            "/plugins/X/html/a.png",
            "/imageproxy/x/image.png",
            "a /b/c d /e/f",
            "/a?b/c",
        ] {
            assert_eq!(has_abs_path(s), reference_has_abs_path(s), "{s:?}");
        }
    }

    /// Run `f` on another thread and fail if it takes longer than `budget` (without waiting
    /// for a runaway to finish).
    fn within(budget: std::time::Duration, what: &str, f: impl FnOnce() + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            f();
            let _ = tx.send(());
        });
        assert!(
            rx.recv_timeout(budget).is_ok(),
            "{what} took longer than {budget:?}"
        );
    }

    /// Regression (review M3): a megabyte of text shaped to make a scanner revisit what it
    /// has seen (`=/` repeated with no whitespace took minutes) is judged quickly, alone and
    /// as part of a response. Every string of every LMS answer passes through these, inline
    /// on an async worker, and comments, descriptions and biographies run to hundreds of KiB.
    #[test]
    fn hostile_megabyte_strings_are_judged_in_linear_time() {
        const MIB: usize = 1024 * 1024;
        let shapes: Vec<String> = vec![
            "=/".repeat(MIB / 2),
            "=/a".repeat(MIB / 3),
            "=/music/1".repeat(MIB / 9),
            "(/x/".repeat(MIB / 4),
            "/".repeat(MIB),
            "=/a?".repeat(MIB / 4),
            "a://".repeat(MIB / 4),
            "http://a".repeat(MIB / 8),
            format!("{}://", "a".repeat(MIB)),
            "imageproxy/".repeat(MIB / 11),
            format!("imageproxy/{}", "%41".repeat(MIB / 3)),
            "1.".repeat(MIB / 2),
            ":1".repeat(MIB / 2),
            "g:1".repeat(MIB / 3),
            "file:".repeat(MIB / 5),
            "\\\\a".repeat(MIB / 3),
            "a:\\".repeat(MIB / 3),
        ];
        // Linear, all of this takes a second or two in a debug build on an idle machine; the
        // budget leaves room for a heavily loaded one. Quadratic, the first shape alone took
        // hours.
        within(
            std::time::Duration::from_secs(120),
            "the scanners",
            move || {
                for s in &shapes {
                    let _ = sensitive_value(s);
                    let _ = text_ok(s);
                }
                // The same text where LMS puts it: under several keys and in a menu.
                let mut items = Vec::new();
                for s in shapes.into_iter().take(4) {
                    items.push(json!({"text": s.clone(), "comment": s.clone(),
                                  "actions": {"go": {"cmd": ["x"], "params": {"p": s}}}}));
                }
                let v = filter_response(Kind::Plain, json!({ "item_loop": items }), &|_| true);
                assert!(v.is_object());
            },
        );
        assert!(sensitive_value(&"=/a".repeat(1000)), "still a path");
        assert!(!sensitive_value(&"AC/DC ".repeat(1000)), "still not a path");
    }

    /// Regression: only http/https/ws/wss/rtsp/mms URLs were checked, so a share or feed on
    /// the home network under any other scheme leaked.
    #[test]
    fn urls_of_any_scheme_to_a_local_host_are_sensitive() {
        for yes in [
            "smb://10.0.0.5/music",
            "SMB://10.0.0.5/music",
            "nfs://nas.example.lan/export",
            "ftp://192.168.1.2/pub",
            "sftp://user@[fd00::1]:22/x",
            "rtmp://127.0.0.1/live",
            "afp://nas.local/Music",
            "Source: smb://10.0.0.5/music",
        ] {
            assert!(sensitive_value(yes), "{yes}");
        }
        for no in ["ftp://ftp.example.com/pub", "rtmp://live.example.com/x"] {
            assert!(!sensitive_value(no), "{no}");
        }
    }

    /// Regression: single-label hosts (`http://nas:9000/`) and alternative IPv4 spellings
    /// (`http://2130706433/`, `http://127.1/`, …) were not recognised as local.
    #[test]
    fn dotless_hosts_and_odd_ipv4_spellings_are_local() {
        for yes in [
            "http://nas:9000/x",
            "http://nas/",
            "https://router./admin",
            "http://2130706433/",
            "http://0x7f000001/",
            "http://0X7F.1/",
            "http://127.1/",
            "http://0/",
            "http://0177.0.0.1/",
            "http://012.0.0.1/",
            "http://0x0a.0.0.1/",
            "http://10.0.1/",
            "http://167772161/",
            "http://100.64.0.1/",
            "http://100.127.255.254/",
            "http://198.18.0.1/",
            "http://0.0.0.0:9000/",
            "http://10%2e0%2e0%2e5/",
            "http://127.0.0.1./",
            "http://[fe80::1%25eth0]/",
            "http://[::ffff:7f00:1]/",
            "http://[::ffff:192.168.0.1]/",
            "http://[64:ff9b::a00:5]/",
            "http://99999999999/",
            "http://a.nip.io/",
        ] {
            assert!(sensitive_value(yes), "{yes}");
        }
        for no in [
            "http://100.128.0.1/",
            "http://8.8.8.8/x",
            "http://134744072/",
            "https://example.com/",
            "https://images.example.com:8443/a.jpg",
        ] {
            assert!(!sensitive_value(no), "{no}");
        }
    }

    /// Regression: bare LAN addresses (`10.0.0.5:9000`, `fe80::1%eth0`) anywhere in a value
    /// leaked: only URLs were checked.
    #[test]
    fn bare_private_addresses_in_text_are_sensitive() {
        for yes in [
            "10.0.0.5:9000",
            "Server at 192.168.1.20",
            "(172.16.0.9)",
            "listening on 127.0.0.1",
            "100.64.1.2",
            "169.254.3.4:80",
            "[fe80::1]:9000",
            "fe80::1%eth0",
            "::1",
            "fd12:3456::7",
            "::ffff:10.0.0.1",
        ] {
            assert!(sensitive_value(yes), "{yes}");
        }
    }

    /// Titles, versions, times and ratings that merely look numeric are left alone.
    #[test]
    fn ordinary_text_is_not_mistaken_for_an_address() {
        for no in [
            "1999",
            "10.5",
            "AC/DC",
            "Live 1990/91",
            "v1.2.3",
            "8.5.2",
            "10.0.19041.1",
            "10:30",
            "12:34:56",
            "Side A 10:30",
            "4.5/5",
            "Track 10.0",
            "1.2.3.4",
            "8.8.8.8",
            "2001: A Space Odyssey",
            "Rock'n'Roll",
            "http",
            "Höhner – Viva Colonia",
            "Ποτάμι",
            "02:4c:41:00:00:01",
            "aa:bb:cc:dd:ee:ff",
            "0.9.1.2",
            "1:10:00:5",
            "spotify:track:1",
            "https://[2001:db8::1]/",
            "https://ec2-54-1-2-3.example.com/a.jpg",
        ] {
            assert!(!sensitive_value(no), "{no}");
        }
    }

    /// Regression: `serverstatus` listed players on other servers (`other_players_loop`,
    /// `sn_players_loop`, with their ids and names) unless `players_loop` happened to be
    /// present, plus the server's version and last scan time.
    #[test]
    fn other_servers_players_and_server_details_never_leak() {
        let other =
            json!({"playerid": "02:4c:41:00:00:09", "name": "Neighbour", "server": "Elsewhere"});
        for raw in [
            json!({"other_players_loop": [other], "sn_players_loop": [other],
                   "other player count": 1, "sn player count": 1,
                   "lastscan": "1700000000", "version": "9.1.1", "info total albums": 12}),
            json!({"players_loop": [], "other_players_loop": [other], "sn_players_loop": [other],
                   "lastscan": "1700000000", "version": "9.1.1"}),
        ] {
            let out = filter_response(Kind::PlayerList, raw, &|_| true);
            let s = out.to_string();
            for leaked in [
                "Neighbour",
                "Elsewhere",
                "02:4c:41:00:00:09",
                "other",
                "sn_",
                "sn player",
                "lastscan",
                "9.1.1",
            ] {
                assert!(!s.contains(leaked), "{leaked} leaked: {s}");
            }
        }
        // Other-server lists are dropped from any response, not only player lists.
        let out = filter_response(
            Kind::Plain,
            json!({"x": {"other_players_loop": [other]}, "y": 1}),
            &|_| true,
        );
        assert_eq!(out, json!({"x": {}, "y": 1}));
    }

    /// Regression: events forwarded `10.0.0.5:9000` and other LAN addresses that are not URLs.
    #[test]
    fn events_drop_lan_addresses_too() {
        for token in [
            "10.0.0.5%3A9000",
            "smb%3A%2F%2F10.0.0.5%2Fmusic",
            "fe80%3A%3A1%25eth0",
            "Kitchen%20192.168.1.5",
        ] {
            let line = format!("aa%3Abb%3Acc%3Add%3Aee%3A01 client new {token}");
            let e = crate::events::parse_line(&line).unwrap();
            assert_eq!(e.tokens[2], "", "{token}");
        }
        let e = crate::events::parse_line("aa%3Abb%3Acc%3Add%3Aee%3A01 playlist newsong 10.5 3")
            .unwrap();
        assert_eq!(e.tokens, vec!["playlist", "newsong", "10.5", "3"]);
    }

    #[test]
    fn my_music_browse_options_are_allowed() {
        for cmd in [
            json!(["albums", 0, 120, "tags:aljyS", "sort:new"]),
            json!(["albums", 0, 100, "tags:aljyS", "sort:random"]),
            json!(["albums", 0, 120, "tags:aljyS", "sort:album", "genre_id:12"]),
            json!([
                "albums",
                0,
                120,
                "tags:aljyS",
                "sort:yearalbum",
                "year:1999"
            ]),
            json!(["albums", 0, 120, "tags:aljyS", "compilation:1"]),
            json!(["albums", 0, 120, "tags:aljyS", "library_id:1a2b3c4d"]),
            json!(["albums", 0, 1, "artist_id:5", "role_id:COMPOSER"]),
            json!(["artists", 0, 200, "role_id:ALBUMARTIST"]),
            json!(["artists", 0, 1, "role_id:CONDUCTOR", "library_id:ABCDEF12"]),
            json!(["artists", 0, 200, "genre_id:12"]),
            json!(["genres", 0, 200, "library_id:1a2b3c4d"]),
            json!(["genres", 0, 1, "genre_id:12"]),
            json!(["years", 0, 500, "hasAlbums:1", "library_id:1a2b3c4d"]),
            json!(["musicfolder", 0, 200, "tags:cdt"]),
            json!(["musicfolder", 0, 200, "folder_id:4321", "tags:cdt"]),
            json!(["libraries"]),
        ] {
            assert!(ok("", cmd).player.is_empty());
        }
        for role in ROLES {
            ok("", json!(["artists", 0, 1, format!("role_id:{role}")]));
        }
        for sel in ["genre_id:12", "year:1999", "folder_id:4321", "track_id:5"] {
            ok(MINE, json!(["playlistcontrol", "cmd:load", sel]));
            ok(MINE, json!(["playlistcontrol", "cmd:add", sel]));
        }
        ok(
            MINE,
            json!(["folderinfo", "items", 0, 100, "folder_id:7", "menu:1"]),
        );
        ok(
            MINE,
            json!(["yearinfo", "items", 0, 100, "year:1999", "menu:1"]),
        );
        ok(
            MINE,
            json!(["genreinfo", "items", 0, 100, "genre_id:3", "menu:1"]),
        );
    }

    /// The music folder browses by numeric id only: a path, a URL or anything else that
    /// could make LMS read (or scan) a location of the client's choosing is refused.
    #[test]
    fn music_folder_takes_one_numeric_id_and_never_a_path() {
        for bad in [
            "folder_id:",
            "folder_id:abc",
            "folder_id:-1",
            "folder_id:1,2",
            "folder_id:/srv/music",
            "folder_id:../1",
            "folder_id:1 OR 1=1",
            "folder_id:1;rescan",
            "folder_id:0x10",
            "folder_id:1234567890123",
            "url:file:///srv/music",
            "url:file:///etc",
            "url:smb://10.0.0.10/music",
            "url:http://lms.example.lan/x",
            "folder:/etc",
            "path:/srv/music",
            "type:audio",
        ] {
            denied("", json!(["musicfolder", 0, 10, bad]));
        }
        denied(
            "",
            json!(["musicfolder", 0, 10, "folder_id:1", "folder_id:2"]),
        );
        denied(
            "",
            json!(["musicfolder", 0, 10, "folder_id:1", "url:file:///x"]),
        );
        denied("", json!(["musicfolder", 0, 501]));
        denied("", json!(["musicfolder", "/srv/music", 10]));
        denied(MINE, json!(["musicfolder", 0, 10]));
        // Playing a folder or its context menu: by id only.
        for bad in [
            "folder_id:/srv/music",
            "folder_id:x",
            "url:file:///srv/music/a",
        ] {
            denied(MINE, json!(["playlistcontrol", "cmd:load", bad]));
            denied(MINE, json!(["folderinfo", "items", 0, 10, bad]));
        }
    }

    /// LMS's music folder answers carry each entry's file URL (its path on the server): the
    /// app gets ids, names and types only.
    #[test]
    fn music_folder_answers_lose_their_paths() {
        let lms = json!({"count": 4, "folder_loop": [
            {"id": 11, "filename": "Jazz", "type": "folder", "url": "file:///srv/music/Jazz", "title": "Jazz"},
            {"id": 12, "filename": "01 Song.flac", "type": "track", "coverid": "c0ffee12", "duration": "3:01",
             "url": "file:///srv/music/Jazz/01%20Song.flac", "title": "Song"},
            {"id": 13, "filename": "/srv/music/odd/name.mp3", "type": "track",
             "url": "smb://10.0.0.10/music/odd/name.mp3", "title": "C:\\Music\\name.mp3"},
            {"id": 14, "filename": "AC/DC Live", "type": "folder", "path": "/srv/music/AC/DC Live"}
        ]});
        let out = filter_response(Kind::Plain, lms, &|_| true);
        let text = out.to_string();
        for leak in ["file:", "/srv/", "smb:", "10.0.0.10", "C:\\\\"] {
            assert!(!text.contains(leak), "{leak} leaked: {text}");
        }
        let rows = out["folder_loop"].as_array().unwrap();
        assert_eq!(rows.len(), 4, "entries stay, only their paths go");
        assert_eq!(
            rows[0],
            json!({"id": 11, "filename": "Jazz", "type": "folder", "title": "Jazz"})
        );
        assert_eq!(rows[1]["title"], "Song");
        assert_eq!(rows[1]["coverid"], "c0ffee12");
        assert!(rows[2].get("filename").is_none() && rows[2].get("title").is_none());
        assert_eq!(rows[3]["filename"], "AC/DC Live");
    }

    /// Regression: `role_id:` took free text, and LMS fails outright on a role it doesn't know.
    #[test]
    fn roles_are_a_fixed_list() {
        let long = "A".repeat(300);
        for bad in [
            "",
            "FOO",
            "albumartist",
            "ALBUMARTIST,COMPOSER",
            "ALBUMARTIST;rescan",
            "COMPOSER ",
            "1",
            "../ARTIST",
            "/srv/music",
            "http://lms.example.lan/",
            long.as_str(),
        ] {
            denied("", json!(["artists", 0, 10, format!("role_id:{bad}")]));
            denied("", json!(["albums", 0, 10, format!("role_id:{bad}")]));
        }
        denied("", json!(["artists", 0, 10, "role_id:ARTIST\u{0}"]));
    }

    #[test]
    fn library_ids_are_short_hex() {
        for bad in [
            "",
            "zz",
            "1a2b-3c4d",
            "1a2b.3c4d",
            "../1a2b",
            "/srv/music",
            "file:///srv/music",
            "1a2b3c4d;rescan",
            "1a2b 3c4d",
            "0123456789abcdef0123456789abcdef0",
        ] {
            for cmd in ["albums", "artists", "genres", "years", "titles"] {
                denied("", json!([cmd, 0, 10, format!("library_id:{bad}")]));
            }
        }
        ok(
            "",
            json!([
                "albums",
                0,
                10,
                "library_id:0123456789abcdef0123456789abcdef"
            ]),
        );
        // `libraries` lists them and takes nothing else (`getid` needs a player and is of
        // no use to the app).
        for bad in [
            json!(["libraries", 0, 10]),
            json!(["libraries", "getid"]),
            json!(["libraries", "url:file:///x"]),
        ] {
            denied("", bad.clone());
            denied(MINE, bad);
        }
        denied(MINE, json!(["libraries"]));
    }

    #[test]
    fn new_browse_parameters_are_typed() {
        for bad in [
            json!(["albums", 0, 10, "genre_id:pop"]),
            json!(["albums", 0, 10, "genre_id:1;rescan"]),
            json!(["albums", 0, 10, "year:1999-2000"]),
            json!(["albums", 0, 10, "year:-1"]),
            json!(["albums", 0, 10, "year:1".to_string() + &"9".repeat(20)]),
            json!(["albums", 0, 10, "year:'1999'"]),
            json!(["albums", 0, 10, "compilation:2"]),
            json!(["albums", 0, 10, "compilation:yes"]),
            json!(["albums", 0, 10, "compilation:1", "compilation:0"]),
            json!(["albums", 0, 10, "sort:newest"]),
            json!(["albums", 0, 10, "sort:new;rescan"]),
            json!(["albums", 0, 10, "artist_id:x"]),
            json!(["albums", 0, 10, "url:file:///srv/music"]),
            json!(["artists", 0, 10, "genre_id:x"]),
            json!(["artists", 0, 10, "compilation:1"]),
            json!(["genres", 0, 10, "genre_id:1,2"]),
            json!(["genres", 0, 10, "genre_id:x"]),
            json!(["years", 0, 10, "year:x"]),
            json!(["years", 0, 10, "hasAlbums:2"]),
        ] {
            denied("", bad);
        }
        for bad in ["year:x", "year:1999.5", "year:/srv", "genre_id:1"] {
            denied(MINE, json!(["yearinfo", "items", 0, 10, bad, "genre_id:x"]));
        }
        denied(MINE, json!(["genreinfo", "items", 0, 10, "genre_id:-1"]));
    }

    /// Regression: an app's `search:` took URLs and paths (`search:http://10.0.0.1/`,
    /// `search:/etc/passwd`), and so did every free-text parameter of the allow-list.
    #[test]
    fn free_text_parameters_refuse_local_urls_and_paths() {
        for bad in [
            "http://10.0.0.1/",
            "http://nas:9000/x",
            "/etc/passwd",
            "file:///etc/passwd",
            "smb://10.0.0.5/music",
            "nfs://music.example.com/x",
            "C:\\Windows\\win.ini",
            "10.0.0.5:9000",
        ] {
            denied(
                MINE,
                json!(["spotty", "items", 0, 10, format!("search:{bad}")]),
            );
            denied("", json!(["albums", 0, 10, format!("search:{bad}")]));
            denied("", json!(["artists", 0, 10, format!("role_id:{bad}")]));
            denied("", json!(["search", 0, 10, format!("term:{bad}")]));
            denied("", json!(["playlists", 0, 10, format!("search:{bad}")]));
            admin_denied(json!(["playlists", "new", format!("name:{bad}")]));
            admin_denied(json!([
                "playlists",
                "rename",
                "playlist_id:1",
                format!("newname:{bad}")
            ]));
        }
        for good in [
            "AC/DC",
            "Live 1990/91",
            "http",
            "Sigur Rós",
            "4.5/5",
            "10:30",
            "https://feeds.example.com/podcast.xml",
        ] {
            ok(
                MINE,
                json!(["spotty", "items", 0, 10, format!("search:{good}")]),
            );
            ok("", json!(["albums", 0, 10, format!("search:{good}")]));
            ok("", json!(["search", 0, 10, format!("term:{good}")]));
        }
    }
}
