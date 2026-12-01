//! Test harness: the real gateway (in-process) in front of a minimal fake LMS, plus an
//! in-memory secure store, an event collector and a TCP proxy that can cut connections.
#![allow(dead_code)]

pub mod flac;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anywhere_gateway::accounts::{Accounts, Role};
use anywhere_gateway::{Config, Gateway, router};
use anywhere_mobile::{
    EventListener, EventsState, SecureStore, Server, ServerEvent, Session, SessionObserver,
    StoreError, StoredCredentials,
};
use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::response::IntoResponse;
use axum::routing::any;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::net::tcp::OwnedWriteHalf;

pub const PW: &str = "correct horse battery";

/// The secret the test gateway signs plays with (test-only, not a real secret).
pub const PLAYS_SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// Plays the fake LMS plugin recorded: (track id, played_at, gateway key).
pub fn recorded_plays(lms: &FakeLms) -> Vec<(u64, u64, String)> {
    lms.rpc_calls()
        .iter()
        .filter(|p| p[1][0] == "anywhere" && p[1][1] == "play_record")
        .filter_map(|p| {
            let arg = |n: &str| {
                p[1].as_array()?.iter().find_map(|a| {
                    a.as_str()?
                        .strip_prefix(&format!("{n}:"))
                        .map(str::to_string)
                })
            };
            Some((
                arg("track_id")?.parse().ok()?,
                arg("played_at")?.parse().ok()?,
                arg("key")?,
            ))
        })
        .collect()
}

/// Home players the fake LMS knows (not granted to anyone in these tests).
pub const HOME_PLAYER: &str = "aa:bb:cc:dd:ee:01";

/// Canned LMS JSON-RPC results.
/// The fake LMS's alarms for any player, and the sounds it offers (with LMS's own URLs,
/// which must never reach the app).
fn fake_alarm(words: &Value) -> Value {
    let w = |i: usize| words[i].as_str().unwrap_or("");
    match (w(0), w(1)) {
        ("alarm", "playlists") => json!({"item_loop": [
            {"category": "CURRENT_PLAYLIST", "title": "{ALARM_USE_CURRENT_PLAYLIST}"},
            {"category": "FAVORITES", "title": "Morning radio", "url": "http://radio.example.com/stream"}
        ]}),
        ("alarms", _) => json!({"count": 1, "alarms_loop": [
            {"id": "1a2b3c4d", "dow": "1,2,3,4,5", "enabled": "1", "repeat": "1", "time": "25200",
             "volume": "40", "shufflemode": "0", "url": "http://radio.example.com/stream"}
        ]}),
        ("alarm", "add") => json!({"id": "5e6f7a8b"}),
        ("playerpref", _) => json!({"_p2": "1"}),
        _ => json!({}),
    }
}

/// A track's credits as LMS gives them for `tags:AS` (invented names).
fn fake_credits() -> Value {
    json!({"count": 1, "titles_loop": [{
        "id": 1, "title": "One",
        "albumartist": "Example Ensemble", "albumartist_ids": "3",
        "artist": "Singer One, Singer Two", "artist_ids": "21,22",
        "composer": "Some Composer", "composer_ids": "41",
        "conductor": "A Conductor", "conductor_ids": "51",
        "url": "file:///srv/music/x/1.flac"
    }]})
}

/// The Music & Artist Information plugin (invented names): artist 3 has a biography with
/// HTML and a photo on an external host; album 8 has a review; anything else has nothing.
fn fake_mai(words: &Value) -> Value {
    match (words[1].as_str(), words[2].as_str()) {
        (Some("biography"), Some("artist_id:3")) => json!({
            "artist_id": "3", "artist": "Invented Artist",
            "biography": "<p>An invented artist &amp; friends.</p><script>x()</script><p>Second.</p>"
        }),
        (Some("artistphoto"), Some("artist_id:3")) => json!({
            "artist_id": "3", "url": "https://images.example.com/a/3.jpg",
            "credits": "Discogs", "width": "600", "height": "600"
        }),
        (Some("albumreview"), Some("album_id:8")) => json!({
            "album_id": "8", "albumreview": "A <i>fine</i> record."
        }),
        _ => json!({"error": "No information found"}),
    }
}

/// Classical works, as LMS 9.1.1 answered them (ids as numbers in one row and strings in
/// another, a "favourite" URL the gateway must strip).
fn fake_works() -> Value {
    json!({"count": 2, "works_loop": [
        {"work_id": 1, "work": "Goldberg Variations", "composer": "B Composer", "composer_id": 4,
         "album_id": "1,4", "textkey": "B", "artwork_track_id": "abcdef12",
         "favorites_url": "db:work.title=Goldberg%20Variations&composer.name=B%20Composer",
         "favorites_title": "B Composer: Goldberg Variations"},
        {"work_id": "2", "work": "Symphony No. 5", "composer": "A Composer", "composer_id": "7",
         "album_id": "2,3", "textkey": "A"}
    ]})
}

/// The recordings of work 1: one album without a performance tag, one with two performances.
fn fake_recordings() -> Value {
    json!({"count": 3, "albums_loop": [
        {"id": 4, "album": "A Piano Recital", "year": 2001, "work_id": 1, "work_name": "Goldberg Variations",
         "composer": "B Composer", "performance": ""},
        {"id": 1, "album": "Two Performances", "year": 2002, "work_id": 1, "performance": "1955",
         "artists": "A Pianist,An Orchestra", "artist_ids": "5,6", "artwork_track_id": "abcdef12"},
        {"id": 1, "album": "Two Performances", "year": 2002, "work_id": 1, "performance": "1981",
         "artists": "A Pianist", "artist_ids": "5"}
    ]})
}

/// Album 1's tracks: two performances of work 1, two movements each, then an encore that
/// belongs to no work.
fn fake_work_tracks() -> Value {
    let t = |id: u64, title: &str, n: u64, performance: &str| {
        json!({"id": id, "title": title, "tracknum": n.to_string(), "album_id": "1", "album": "Two Performances",
               "work": "Goldberg Variations", "work_id": 1, "performance": performance,
               "composer": "B Composer", "albumartist": "A Pianist",
               "url": format!("file:///srv/music/two/{n}.flac")})
    };
    json!({"count": 5, "titles_loop": [
        t(31, "Aria", 1, "1955"), t(32, "Variation 1", 2, "1955"),
        t(33, "Aria", 3, "1981"), t(34, "Variation 1", 4, "1981"),
        {"id": 35, "title": "Encore", "tracknum": "5", "album_id": "1", "album": "Two Performances"}
    ]})
}

fn fake_result(cmd: &str) -> Value {
    match cmd {
        "works" => fake_works(),
        "albums" => json!({"count": 2, "albums_loop": [
            {"id": 7, "album": "First Album", "artist": "Artist", "artist_id": 3, "year": 1999, "artwork_track_id": "abcdef12"},
            {"id": 8, "album": "Second Album", "url": "file:///srv/music/x"}
        ]}),
        "titles" => json!({"count": 2, "titles_loop": [
            {"id": 1, "title": "One", "tracknum": "1", "duration": "61.5", "coverid": "abcdef12"},
            {"id": 2, "title": "Two", "tracknum": "2", "url": "file:///srv/music/x/2.flac"}
        ]}),
        "artists" => json!({"count": 1, "artists_loop": [{"id": 3, "artist": "Artist"}]}),
        "genres" => json!({"count": 1, "genres_loop": [{"id": 4, "genre": "Jazz"}]}),
        "search" => json!({"count": 3,
            "contributors_count": 1, "albums_count": 4, "tracks_count": 30,
            "contributors_loop": [{"contributor": "Artist", "contributor_id": 3}],
            "albums_loop": [{"album": "First Album", "album_id": 7, "artist": "Artist"}],
            "tracks_loop": [{"track": "One", "track_id": 1, "url": "file:///srv/music/x/1.flac"}]}),
        "players" => json!({"count": 1, "players_loop": [
            {"playerid": HOME_PLAYER, "name": "Home One", "ip": "10.0.0.31:4000", "connected": 1}
        ]}),
        "status" => json!({"player_name": "Phone", "mode": "play", "time": 12.5, "duration": 61.5,
            "mixer volume": 40, "playlist_tracks": 2, "playlist_cur_index": "0",
            "playlist_loop": [{"id": 1, "title": "One", "coverid": "abcdef12", "playlist index": 0}]}),
        "years" => json!({"count": 2, "years_loop": [{"year": 2001}, {"year": 1999}]}),
        "musicfolder" => json!({"count": 2, "folder_loop": [
            {"id": 12, "type": "folder", "title": "Jazz"},
            {"id": 13, "type": "track", "title": "One", "coverid": "abcdef12", "duration": "1:01",
             "url": "file:///srv/music/Jazz/one.flac"}
        ]}),
        "libraries" => json!({"folder_loop": [{"id": "ab12", "name": "Classical"}]}),
        "favorites" => json!({"title": "Favourites", "count": 2, "loop_loop": [
            {"id": "f0.0", "name": "Radio", "isaudio": 1, "hasitems": 0},
            {"id": "f0.1", "name": "Folder", "isaudio": 0, "hasitems": 1}
        ]}),
        "playlists" => json!({"count": 1, "playlists_loop": [{"id": 5, "playlist": "Road trip"}],
            "playlisttracks_loop": [{"id": 1, "title": "One", "duration": 61}]}),
        "apps" => json!({"count": 1, "appss_loop": [
            {"cmd": "someapp", "name": "Some App", "icon": "plugins/SomeApp/html/images/icon.png"}
        ]}),
        "radios" => {
            json!({"count": 1, "radioss_loop": [{"cmd": "someradio", "name": "Some Radio"}]})
        }
        // The player's home menu: library entries (dropped by the gateway) and plugins.
        "menu" => json!({"count": 5, "item_loop": [
            {"id": "myMusicAlbums", "node": "myMusic", "actions": {"go": {"cmd": ["browselibrary", "items"], "params": {"mode": "albums"}}}},
            {"id": "pluginSomePlugin", "node": "myMusic", "text": "Some Plugin", "actions": {"go": {"cmd": ["someplugin", "items"], "params": {"menu": "1"}}}},
            {"id": "randomplay", "node": "myMusic", "isANode": 1, "text": "Random Mix"},
            {"id": "randomtracks", "node": "randomplay", "text": "Song Mix", "nextWindow": "nowPlaying", "actions": {"go": {"cmd": ["randomplay", "tracks"]}}},
            {"id": "opmlsomeapp", "node": "", "text": "Some App", "actions": {"go": {"cmd": ["someapp", "items"], "params": {"menu": "someapp"}}}}
        ]}),
        // A context menu, as LMS builds them: library links, a plugin's "more like this",
        // and the file's location (which the gateway must never pass on).
        "trackinfo" | "albuminfo" | "artistinfo" | "genreinfo" | "yearinfo" | "folderinfo"
        | "playlistinfo" => json!({"count": 4, "title": "One", "item_loop": [
            {"text": "Artist: Artist", "actions": {"go": {"cmd": ["browselibrary", "items"], "params": {"mode": "albums", "artist_id": "3", "menu": "1"}}}},
            {"text": "More like this", "nextWindow": "nowPlaying", "actions": {"go": {"cmd": ["someplugin", "mix"], "params": {"track_id": "7"}}}},
            {"text": "Location: /srv/music/Jazz/one.flac"},
            {"text": "Duration: 1:01"},
            {"text": "Instant mix", "nextWindow": "nowPlaying", "actions": {"go": {"cmd": ["audiomuseai", "mix"], "params": {"track_id": "7"}}}},
            {"text": "Similar tracks", "actions": {"go": {"cmd": ["audiomuseai", "similar"], "params": {"track_id": "7"}}}}
        ]}),
        // AudioMuse-AI's list of similar tracks.
        "audiomuseai" => json!({"count": 2, "item_loop": [
            {"text": "Two\nArtist", "type": "audio", "actions": {"play": {"cmd": ["playlistcontrol"], "params": {"cmd": "load", "track_id": "2"}}}},
            {"text": "Three\nArtist", "type": "audio", "actions": {"play": {"cmd": ["playlistcontrol"], "params": {"cmd": "load", "track_id": "3"}}}}
        ]}),
        // Don't Stop The Music's settings for a player: off, two providers.
        "dontstopthemusicsetting" => json!({"count": 3, "item_loop": [
            {"text": "Disabled", "radio": 1, "actions": {"do": {"player": 0, "cmd": ["playerpref", "plugin.dontstopthemusic:provider", 0]}}},
            {"text": "Random songs", "radio": 0, "actions": {"do": {"player": 0, "cmd": ["playerpref", "plugin.dontstopthemusic:provider", "PLUGIN_RANDOM_TRACK"]}}},
            {"text": "Similar tracks", "radio": 0, "actions": {"do": {"player": 0, "cmd": ["playerpref", "plugin.dontstopthemusic:provider", "PLUGIN_DSTM_SIMILAR"]}}}
        ]}),
        // An app's menus: a search box and something to play.
        "someapp" => json!({"count": 2, "item_loop": [
            {"text": "Search", "type": "search", "actions": {"go": {"cmd": ["someapp", "items"], "params": {"item_id": "0", "search": "__TAGGEDINPUT__", "menu": "someapp"}}}},
            {"text": "A track", "type": "audio", "actions": {"play": {"cmd": ["someapp", "playlist", "play"], "params": {"item_id": "1"}}}}
        ]}),
        // A plugin that needs setting up first.
        "someplugin" => {
            json!({"count": 1, "item_loop": [{"text": "Log in to Some Plugin in its settings"}]})
        }
        _ => json!({}),
    }
}

/// Slimproto frames received (opcode, payload), shared with the reader tasks.
pub type SlimFrames = Arc<Mutex<Vec<([u8; 4], Vec<u8>)>>>;

/// One `/stream.mp3` answer of the fake LMS.
pub struct StreamPlan {
    pub body: Vec<u8>,
    /// Send this many bytes, then wait for the gate before sending the rest.
    pub gate_at: Option<(usize, Arc<tokio::sync::Notify>)>,
}

impl StreamPlan {
    pub fn whole(body: Vec<u8>) -> StreamPlan {
        StreamPlan {
            body,
            gate_at: None,
        }
    }
}

pub struct FakeLms {
    pub http_addr: SocketAddr,
    pub cli_addr: SocketAddr,
    pub slim_addr: SocketAddr,
    pub rpc: Arc<Mutex<Vec<Value>>>,
    pub http_paths: Arc<Mutex<Vec<String>>>,
    cli_clients: Arc<tokio::sync::Mutex<Vec<OwnedWriteHalf>>>,
    /// Slimproto frames received from players, in order (opcode, payload).
    pub slim_frames: SlimFrames,
    /// Slimproto connections accepted so far.
    pub slim_accepted: Arc<AtomicUsize>,
    slim_conns: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<OwnedWriteHalf>>,
    /// Answers for `/stream.mp3`, in order; 404 once they run out.
    pub streams: Arc<Mutex<std::collections::VecDeque<StreamPlan>>>,
    /// Library files (see [`FakeLms::add_track`]): id → (titles item, file).
    pub library: Library,
    /// Sync groups, as LMS keeps them: member → the player whose group it joined.
    pub syncs: Syncs,
    /// When set, every `status` answer is this (sync groups still added).
    pub status: Arc<Mutex<Option<Value>>>,
    /// While set, every `status` answer waits for this to be notified (a slow LMS); see
    /// [`FakeLms::release_status`].
    pub status_gate: StatusGate,
}

pub type StatusGate = Arc<Mutex<Option<Arc<tokio::sync::Notify>>>>;

pub type Library = Arc<Mutex<std::collections::HashMap<u64, (Value, Vec<u8>)>>>;

/// Sync state of the fake LMS. With `refuse` set, `sync <player>` is accepted but does
/// nothing (as when LMS won't group two players).
#[derive(Clone, Default)]
pub struct Syncs {
    pub members: Arc<Mutex<std::collections::HashMap<String, String>>>,
    pub refuse: Arc<std::sync::atomic::AtomicBool>,
}

impl Syncs {
    /// `<player> sync <arg>`: `arg` joins `player`'s group; `-` takes `player` out.
    fn apply(&self, player: &str, arg: &str) {
        let mut m = self.members.lock().unwrap();
        if arg == "-" {
            m.remove(player);
            let followers: Vec<String> = m
                .iter()
                .filter(|(_, master)| *master == player)
                .map(|(k, _)| k.clone())
                .collect();
            // The others carry on together under the first of them.
            if let Some((first, rest)) = followers.split_first() {
                m.remove(first);
                for r in rest {
                    m.insert(r.clone(), first.clone());
                }
            }
        } else if !self.refuse.load(Ordering::SeqCst) {
            let master = m.get(player).cloned().unwrap_or_else(|| player.to_string());
            m.remove(arg);
            m.insert(arg.to_string(), master);
        }
    }

    /// Add `sync_master`/`sync_slaves` to a status answer, as LMS does for grouped players.
    fn annotate(&self, player: &str, status: &mut Value) {
        let m = self.members.lock().unwrap();
        let master = m.get(player).cloned().unwrap_or_else(|| player.to_string());
        let slaves: Vec<&String> = m
            .iter()
            .filter(|(_, v)| **v == master)
            .map(|(k, _)| k)
            .collect();
        if !slaves.is_empty() {
            status["sync_master"] = json!(master);
            status["sync_slaves"] = json!(
                slaves
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            );
        }
    }
}

/// Size of the "huge" cover served for `/music/99999999/…`.
pub const HUGE_COVER: usize = 3 * 1024 * 1024;

impl FakeLms {
    pub async fn start() -> FakeLms {
        let rpc: Arc<Mutex<Vec<Value>>> = Default::default();
        let http_paths: Arc<Mutex<Vec<String>>> = Default::default();
        let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http_addr = http.local_addr().unwrap();
        let streams: Arc<Mutex<std::collections::VecDeque<StreamPlan>>> = Default::default();
        let library: Library = Default::default();
        let syncs = Syncs::default();
        let status: Arc<Mutex<Option<Value>>> = Default::default();
        let status_gate: StatusGate = Default::default();
        let (r, paths, plans, lib, sy, so, sd) = (
            rpc.clone(),
            http_paths.clone(),
            streams.clone(),
            library.clone(),
            syncs.clone(),
            status.clone(),
            status_gate.clone(),
        );
        let app = Router::new().fallback(any(move |req: Request| {
            let (r, paths, plans, lib, sy, so, sd) = (
                r.clone(),
                paths.clone(),
                plans.clone(),
                lib.clone(),
                sy.clone(),
                so.clone(),
                sd.clone(),
            );
            async move {
                let path = req.uri().path().to_string();
                paths.lock().unwrap().push(path.clone());
                if path == "/stream.mp3" {
                    let Some(plan) = plans.lock().unwrap().pop_front() else {
                        return (axum::http::StatusCode::NOT_FOUND, "no stream").into_response();
                    };
                    return stream_response(plan);
                }
                if path == "/jsonrpc.js" {
                    let body = axum::body::to_bytes(req.into_body(), 1 << 20)
                        .await
                        .unwrap_or_default();
                    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
                    let params = v["params"].clone();
                    let cmd = params[1][0].as_str().unwrap_or("").to_string();
                    let track_id = params[1]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p.as_str()?.strip_prefix("track_id:"))
                        .find_map(|id| id.parse::<u64>().ok());
                    let player = params[0].as_str().unwrap_or("").to_string();
                    let arg1 = params[1][1].as_str().unwrap_or("").to_string();
                    r.lock().unwrap().push(params.clone());
                    // `titles … track_id:1,2,3`: several tracks at once.
                    let many: Option<Vec<u64>> = params[1]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p.as_str()?.strip_prefix("track_id:"))
                        .find(|ids| ids.contains(','))
                        .map(|ids| ids.split(',').filter_map(|i| i.parse().ok()).collect());
                    let has_key = |prefix: &str| {
                        params[1]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|p| p.as_str().is_some_and(|s| s.starts_with(prefix)))
                    };
                    let has = |want: &str| {
                        params[1]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|p| p.as_str() == Some(want))
                    };
                    let role = params[1]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find_map(|p| p.as_str()?.strip_prefix("role_id:"))
                        .map(str::to_string);
                    let mut result = match track_id {
                        // A track's credits (`tags:AS`), with LMS's comma-joined names and ids.
                        Some(_) if cmd == "titles" && has("tags:AS") => fake_credits(),
                        _ if cmd == "titles" && many.is_some() => {
                            // Added tracks, then the canned ones (tracks 1 and 2).
                            let l = lib.lock().unwrap();
                            let canned = fake_result("titles");
                            let items: Vec<Value> = many
                                .unwrap()
                                .iter()
                                .filter_map(|id| {
                                    l.get(id).map(|(i, _)| i.clone()).or_else(|| {
                                        canned["titles_loop"]
                                            .as_array()?
                                            .iter()
                                            .find(|t| t["id"].as_u64() == Some(*id))
                                            .cloned()
                                    })
                                })
                                .collect();
                            json!({"count": items.len(), "titles_loop": items})
                        }
                        Some(id) if cmd == "titles" => match lib.lock().unwrap().get(&id) {
                            Some((item, _)) => json!({"count": 1, "titles_loop": [item]}),
                            None => json!({"count": 0}),
                        },
                        _ if cmd == "alarm"
                            || cmd == "alarms"
                            || (cmd == "playerpref" && arg1 == "alarmsEnabled") =>
                        {
                            fake_alarm(&params[1])
                        }
                        _ if cmd == "musicartistinfo" => fake_mai(&params[1]),
                        // Classical works: a work's recordings, and a recording's tracks.
                        _ if cmd == "albums" && has_key("work_id:") => fake_recordings(),
                        // Album 1 holds two performances of work 1 (and LMS answers a
                        // work's tracks only for one named performance, so the app asks
                        // for the album's tracks and picks the recording out itself).
                        _ if cmd == "titles" && has("album_id:1") => fake_work_tracks(),
                        // Saving the queue: the saved playlist's id, as LMS answers.
                        _ if cmd == "playlist" && arg1 == "save" => json!({"__playlist_id": 77}),
                        _ => fake_result(&cmd),
                    };
                    // The A–Z index (`tags:Z`) of albums and artists.
                    if (cmd == "albums" || cmd == "artists") && has("tags:Z") {
                        result["indexList"] = json!([["A", 2], ["B", 1], ["Ö", 3]]);
                    }
                    // "Appears as": one row of an artist's albums in a role, and the count.
                    if cmd == "albums" && params[1][2] == json!("1") && role.is_some() {
                        result["count"] = json!(match role.as_deref() {
                            Some("COMPOSER") => 12,
                            Some("CONDUCTOR") => 3,
                            _ => 0,
                        });
                    }
                    if cmd == "sync" {
                        sy.apply(&player, &arg1);
                    }
                    if cmd == "anywhere" && arg1 == "play_record" {
                        // The plugin's play_record (the gateway's own tests check its
                        // signature): record once per key, like the plugin.
                        let key_of = |p: &Value| {
                            p[1].as_array()
                                .into_iter()
                                .flatten()
                                .find_map(|a| a.as_str()?.strip_prefix("key:").map(str::to_string))
                        };
                        let log = r.lock().unwrap();
                        let me = key_of(log.last().unwrap());
                        let seen = log
                            .iter()
                            .filter(|p| p[1][0] == "anywhere" && key_of(p) == me)
                            .count();
                        result = if seen > 1 {
                            json!({"error": "duplicate"})
                        } else {
                            json!({"ok": 1})
                        };
                    }
                    if cmd == "status" {
                        if let Some(st) = so.lock().unwrap().clone() {
                            result = st;
                        }
                        sy.annotate(&player, &mut result);
                        // The whole queue (`status 0 N`): both of its library tracks.
                        if arg1 == "0" && so.lock().unwrap().is_none() {
                            result["playlist_loop"] = json!([
                                {"id": 1, "title": "One", "playlist index": 0},
                                {"id": 2, "title": "Two", "playlist index": 1}
                            ]);
                        }
                    }
                    let gate = sd.lock().unwrap().clone();
                    if cmd == "status"
                        && let Some(gate) = gate
                    {
                        gate.notified().await;
                    }
                    // `time ?`: LMS's own idea of the position, the status's `time`.
                    if cmd == "time" && arg1 == "?" {
                        let t = so
                            .lock()
                            .unwrap()
                            .as_ref()
                            .and_then(|st| st.get("time").cloned())
                            .unwrap_or(json!(12.5));
                        result = json!({"_time": t});
                    }
                    let reply = json!({"id": 1, "method": "slim.request", "result": result});
                    return ([("content-type", "application/json")], reply.to_string())
                        .into_response();
                }
                if let Some(id) = path
                    .strip_prefix("/music/")
                    .and_then(|p| p.strip_suffix("/download"))
                {
                    let file = id
                        .parse::<u64>()
                        .ok()
                        .and_then(|id| lib.lock().unwrap().get(&id).map(|(_, f)| f.clone()));
                    return match file {
                        Some(f) => ([("content-type", "audio/flac")], f).into_response(),
                        None => (axum::http::StatusCode::NOT_FOUND, "").into_response(),
                    };
                }
                if path.starts_with("/music/99999999/") {
                    return ([("content-type", "image/jpeg")], vec![0xffu8; HUGE_COVER])
                        .into_response();
                }
                if path.starts_with("/music/66666666/") {
                    return ([("content-type", "text/html")], "<script>alert(1)</script>")
                        .into_response();
                }
                if let Some(rest) = path.strip_prefix("/imageproxy/")
                    && let Some((encoded, name)) = rest.rsplit_once('/')
                    && name.starts_with("image.")
                {
                    // As LMS does when asked for a proxied image with an extension but no
                    // size: a redirect to the external URL, not the image (issue #37).
                    let url = encoded
                        .replace("%3A", ":")
                        .replace("%2F", "/")
                        .replace("%2E", ".");
                    return (
                        axum::http::StatusCode::MOVED_PERMANENTLY,
                        [("location", url)],
                        Body::empty(),
                    )
                        .into_response();
                }
                if path.starts_with("/music/")
                    || path.starts_with("/html/images/")
                    || path.starts_with("/imageproxy/")
                {
                    return (
                        [("content-type", "image/jpeg")],
                        Body::from(b"IMAGEDATA".to_vec()),
                    )
                        .into_response();
                }
                ([("content-type", "text/plain")], "LMS internal page").into_response()
            }
        }));
        tokio::spawn(async move { axum::serve(http, app).await.unwrap() });

        let cli = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cli_addr = cli.local_addr().unwrap();
        let cli_clients: Arc<tokio::sync::Mutex<Vec<OwnedWriteHalf>>> = Default::default();
        let cc = cli_clients.clone();
        tokio::spawn(async move {
            while let Ok((sock, _)) = cli.accept().await {
                let (mut rd, wr) = sock.into_split();
                cc.lock().await.push(wr);
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    while let Ok(n) = rd.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                    }
                });
            }
        });

        // Slimproto: record what players send; tests write frames to the connections.
        let slim = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let slim_addr = slim.local_addr().unwrap();
        let slim_frames: SlimFrames = Default::default();
        let slim_accepted = Arc::new(AtomicUsize::new(0));
        let (conn_tx, conn_rx) = tokio::sync::mpsc::unbounded_channel();
        let (frames, accepted) = (slim_frames.clone(), slim_accepted.clone());
        tokio::spawn(async move {
            while let Ok((sock, _)) = slim.accept().await {
                accepted.fetch_add(1, Ordering::SeqCst);
                let (mut rd, wr) = sock.into_split();
                let _ = conn_tx.send(wr);
                let frames = frames.clone();
                tokio::spawn(async move {
                    let mut reader = anywhere_core::proto::ClientFrameReader::default();
                    let mut buf = [0u8; 8192];
                    while let Ok(n) = rd.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        reader.push(&buf[..n]);
                        while let Ok(Some((op, payload))) = reader.next_frame() {
                            frames.lock().unwrap().push((op, payload));
                        }
                    }
                });
            }
        });

        FakeLms {
            http_addr,
            cli_addr,
            slim_addr,
            rpc,
            http_paths,
            cli_clients,
            slim_frames,
            slim_accepted,
            slim_conns: tokio::sync::Mutex::new(conn_rx),
            streams,
            library,
            syncs,
            status,
            status_gate,
        }
    }

    /// Hold every `status` answer until [`FakeLms::release_status`].
    pub fn hold_status(&self) {
        *self.status_gate.lock().unwrap() = Some(Arc::new(tokio::sync::Notify::new()));
    }

    /// Answer the `status` requests held so far, and stop holding them.
    pub fn release_status(&self) {
        if let Some(g) = self.status_gate.lock().unwrap().take() {
            g.notify_waiters();
        }
    }

    /// Lyrics in a library track's tags (LMS's `lyrics`, tag `w`).
    pub fn set_lyrics(&self, id: u64, text: &str) {
        if let Some((item, _)) = self.library.lock().unwrap().get_mut(&id) {
            item["lyrics"] = json!(text);
        }
    }

    /// A local library file the gateway may analyse (LMS type `kind`).
    pub fn add_track(&self, id: u64, kind: &str, file: Vec<u8>) {
        let item = json!({
            "id": id, "title": format!("Track {id}"), "type": kind,
            "url": format!("file:///srv/music/{id}.{kind}"), "filesize": file.len(),
            "modificationTime": "Tuesday, 1 January 2030",
        });
        self.library.lock().unwrap().insert(id, (item, file));
    }

    /// The next Slimproto connection from the gateway (5 s at most).
    pub async fn slim_conn(&self) -> OwnedWriteHalf {
        tokio::time::timeout(Duration::from_secs(5), self.slim_conns.lock().await.recv())
            .await
            .expect("the gateway never connected to LMS")
            .unwrap()
    }

    /// Opcodes received, as strings; STAT frames as their event (`STMs`).
    pub fn slim_events(&self) -> Vec<String> {
        self.slim_frames
            .lock()
            .unwrap()
            .iter()
            .map(|(op, p)| {
                if op == b"STAT" && p.len() >= 4 {
                    String::from_utf8_lossy(&p[..4]).into_owned()
                } else {
                    String::from_utf8_lossy(op).into_owned()
                }
            })
            .collect()
    }

    /// Payloads of every frame received with this opcode.
    pub fn slim_payloads(&self, op: &[u8; 4]) -> Vec<Vec<u8>> {
        self.slim_frames
            .lock()
            .unwrap()
            .iter()
            .filter(|(o, _)| o == op)
            .map(|(_, p)| p.clone())
            .collect()
    }

    pub fn stream_requests(&self) -> usize {
        self.http_paths()
            .iter()
            .filter(|p| *p == "/stream.mp3")
            .count()
    }

    /// Send a notification line to every CLI listener (the gateway's event feed).
    pub async fn cli_send(&self, line: &str) {
        for w in self.cli_clients.lock().await.iter_mut() {
            let _ = w.write_all(format!("{line}\n").as_bytes()).await;
        }
    }

    pub async fn cli_listeners(&self) -> usize {
        self.cli_clients.lock().await.len()
    }

    pub fn rpc_calls(&self) -> Vec<Value> {
        self.rpc.lock().unwrap().clone()
    }

    pub fn http_paths(&self) -> Vec<String> {
        self.http_paths.lock().unwrap().clone()
    }
}

/// A `/stream.mp3` answer: the body in 16 KiB pieces, pausing at the gate if there is one.
fn stream_response(plan: StreamPlan) -> axum::response::Response {
    use axum::body::Bytes;
    let StreamPlan { body, gate_at } = plan;
    let body = Arc::new(body);
    let stream = futures_util::stream::unfold(0usize, move |pos| {
        let (body, gate) = (body.clone(), gate_at.clone());
        async move {
            if pos >= body.len() {
                return None;
            }
            let mut end = (pos + 16 * 1024).min(body.len());
            if let Some((at, notify)) = &gate {
                if pos == *at {
                    notify.notified().await;
                } else if pos < *at {
                    end = end.min(*at);
                }
            }
            Some((
                Ok::<_, std::io::Error>(Bytes::copy_from_slice(&body[pos..end])),
                end,
            ))
        }
    });
    axum::response::Response::builder()
        .header("content-type", "audio/flac")
        .body(Body::from_stream(stream))
        .unwrap()
}

pub struct Harness {
    pub lms: FakeLms,
    pub addr: SocketAddr,
    pub accounts: Arc<Accounts>,
    /// The analysis cache folder made for this harness, removed when it is dropped (every
    /// test run used to leave one behind in the system's temp folder).
    scratch: std::path::PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

impl Harness {
    pub async fn start() -> Harness {
        Self::start_with(|_| {}).await
    }

    /// With track analysis on (a fresh cache directory) and `tweak` applied to the config.
    pub async fn start_with(tweak: impl FnOnce(&mut Config)) -> Harness {
        let lms = FakeLms::start().await;
        let cache = std::env::temp_dir().join(format!(
            "anywhere-mobile-an-{}",
            anywhere_gateway::random_id()
        ));
        let mut cfg = Config {
            lms_slimproto: lms.slim_addr.to_string(),
            lms_http: lms.http_addr.to_string(),
            lms_cli: lms.cli_addr.to_string(),
            lms_ips: vec![Ipv4Addr::LOCALHOST],
            auth_timeout: Duration::from_millis(500),
            analysis_cache_dir: Some(cache.clone()),
            plays_secret: Some(PLAYS_SECRET.into()),
            ..Config::default()
        };
        tweak(&mut cfg);
        let accounts = Arc::new(Accounts::in_memory().unwrap());
        accounts.create_user("alice", PW, Role::Listener).unwrap();
        accounts.create_user("bob", PW, Role::Listener).unwrap();
        let gw = Gateway::new(cfg, accounts.clone());
        let app = router(gw);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap()
        });
        Harness {
            lms,
            addr,
            accounts,
            scratch: cache,
        }
    }

    pub fn server(&self) -> Arc<Server> {
        Server::new(format!("http://{}", self.addr)).unwrap()
    }

    pub fn session(&self, store: Arc<MemStore>) -> Arc<Session> {
        Session::new(self.server(), store, "Test phone".into()).unwrap()
    }

    /// A session for alice, signed in with her password.
    pub async fn alice(&self) -> (Arc<Session>, Arc<MemStore>) {
        let store = MemStore::new();
        let s = self.session(store.clone());
        s.login("alice".into(), PW.into(), None).await.unwrap();
        (s, store)
    }
}

/// An in-memory [`SecureStore`] that counts writes.
#[derive(Default)]
pub struct MemStore {
    pub creds: Mutex<Option<StoredCredentials>>,
    pub saves: AtomicUsize,
    pub clears: AtomicUsize,
    /// Fail every save, as a broken keystore would.
    pub fail_saves: std::sync::atomic::AtomicBool,
}

impl MemStore {
    pub fn new() -> Arc<MemStore> {
        Arc::new(MemStore::default())
    }

    pub fn with(creds: StoredCredentials) -> Arc<MemStore> {
        let s = MemStore::default();
        *s.creds.lock().unwrap() = Some(creds);
        Arc::new(s)
    }

    pub fn get(&self) -> Option<StoredCredentials> {
        self.creds.lock().unwrap().clone()
    }

    pub fn saves(&self) -> usize {
        self.saves.load(Ordering::SeqCst)
    }
}

impl SecureStore for MemStore {
    fn load(&self) -> Result<Option<StoredCredentials>, StoreError> {
        Ok(self.get())
    }
    fn save(&self, credentials: StoredCredentials) -> Result<(), StoreError> {
        self.saves.fetch_add(1, Ordering::SeqCst);
        if self.fail_saves.load(Ordering::SeqCst) {
            return Err(StoreError::Failed {
                detail: "keystore unavailable".into(),
            });
        }
        *self.creds.lock().unwrap() = Some(credentials);
        Ok(())
    }
    fn clear(&self) -> Result<(), StoreError> {
        self.clears.fetch_add(1, Ordering::SeqCst);
        *self.creds.lock().unwrap() = None;
        Ok(())
    }
}

/// A scripted gateway for sign-in cases the real one can't be made to show at will: a
/// refresh that is held, or refused as expired, revoked or by a proxy; a sign-out refused
/// in those ways; and artwork that takes a while (counting how many are in flight at
/// once). Tokens are `access-<n>` and `refresh-<n>`, `n` counting every one issued.
pub struct FakeAuth {
    pub addr: SocketAddr,
    pub state: Arc<FakeAuthState>,
}

#[derive(Default)]
pub struct FakeAuthState {
    /// Refreshes asked for, and tokens issued (sign-ins and refreshes).
    pub refreshes: AtomicUsize,
    pub issued: AtomicUsize,
    /// When set, a refresh waits for this before answering.
    pub hold_refresh: Mutex<Option<Arc<tokio::sync::Notify>>>,
    /// When set, a refresh is refused with this status and body.
    pub refuse_refresh: Mutex<Option<(u16, String)>>,
    /// Answers for the next sign-outs, one each, before `logout_answer`.
    pub logout_once: Mutex<std::collections::VecDeque<(u16, String)>>,
    /// When set, a sign-out is answered with this status and body (else 204).
    pub logout_answer: Mutex<Option<(u16, String)>>,
    /// Sign-outs asked for, with the bearer token each carried.
    pub logouts: Mutex<Vec<String>>,
    /// The body of every password sign-in.
    pub logins: Mutex<Vec<Value>>,
    /// Artwork requests in flight now, and the most at once.
    pub art_now: AtomicUsize,
    pub art_peak: AtomicUsize,
}

/// The JSON body of the gateway's own refusal of a refresh. `reason`: what it says on top
/// (`"expired"` for a sign-in that ran out).
pub fn gateway_refusal(reason: Option<&str>) -> String {
    let mut v = json!({ "error": "invalid credentials" });
    if let Some(r) = reason {
        v["reason"] = json!(r);
    }
    v.to_string()
}

impl FakeAuth {
    pub async fn start() -> FakeAuth {
        let state = Arc::new(FakeAuthState::default());
        let st = state.clone();
        let app = Router::new().fallback(any(move |req: Request| {
            let st = st.clone();
            async move { fake_auth(st, req).await }
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        FakeAuth { addr, state }
    }

    pub fn server(&self) -> Arc<Server> {
        Server::new(format!("http://{}", self.addr)).unwrap()
    }

    /// A session holding a saved sign-in (`refresh-start`), nothing asked of the gateway yet.
    pub fn saved_session(&self) -> (Arc<Session>, Arc<MemStore>) {
        let store = MemStore::with(StoredCredentials {
            refresh_token: "refresh-start".into(),
            device_id: 1,
        });
        let s = Session::new(self.server(), store.clone(), "Test phone".into()).unwrap();
        (s, store)
    }

    pub fn refuse_refresh(&self, status: u16, body: &str) {
        *self.state.refuse_refresh.lock().unwrap() = Some((status, body.to_string()));
    }

    pub fn answer_logout(&self, status: u16, body: &str) {
        *self.state.logout_answer.lock().unwrap() = Some((status, body.to_string()));
    }

    /// Answer the next sign-out only so; later ones as before.
    pub fn answer_logout_once(&self, status: u16, body: &str) {
        self.state
            .logout_once
            .lock()
            .unwrap()
            .push_back((status, body.to_string()));
    }
}

fn fake_reply(status: u16, body: String) -> axum::response::Response {
    let status = axum::http::StatusCode::from_u16(status).unwrap();
    let kind = if body.starts_with('{') {
        "application/json"
    } else {
        "text/html"
    };
    (status, [("content-type", kind)], body).into_response()
}

async fn fake_auth(st: Arc<FakeAuthState>, req: Request) -> axum::response::Response {
    let issue = |st: &FakeAuthState| {
        let n = st.issued.fetch_add(1, Ordering::SeqCst) + 1;
        fake_reply(
            200,
            json!({
                "access_token": format!("access-{n}"), "refresh_token": format!("refresh-{n}"),
                "expires_in": 900,
                "user": {"username": "alice", "role": "listener"},
                "device": {"id": 1, "name": "Test phone", "mac": "02:4c:41:00:00:01"},
            })
            .to_string(),
        )
    };
    let bearer = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
        .to_string();
    let path = req.uri().path().to_string();
    match path.as_str() {
        "/v1/auth/login" => {
            let body = axum::body::to_bytes(req.into_body(), 64 * 1024)
                .await
                .unwrap_or_default();
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let right = v["password"] == PW;
            st.logins.lock().unwrap().push(v);
            if right {
                issue(&st)
            } else {
                fake_reply(401, gateway_refusal(None))
            }
        }
        "/v1/auth/refresh" => {
            st.refreshes.fetch_add(1, Ordering::SeqCst);
            let hold = st.hold_refresh.lock().unwrap().clone();
            if let Some(h) = hold {
                h.notified().await;
            }
            let refuse = st.refuse_refresh.lock().unwrap().clone();
            match refuse {
                Some((status, body)) => fake_reply(status, body),
                None => issue(&st),
            }
        }
        "/v1/auth/logout" => {
            st.logouts.lock().unwrap().push(bearer);
            let once = st.logout_once.lock().unwrap().pop_front();
            let answer = once.or_else(|| st.logout_answer.lock().unwrap().clone());
            match answer {
                Some((status, body)) => fake_reply(status, body),
                None => axum::http::StatusCode::NO_CONTENT.into_response(),
            }
        }
        "/v1/me" => fake_reply(
            200,
            json!({
                "user": {"username": "alice", "role": "listener"},
                "device": {"id": 1, "name": "Test phone", "mac": "02:4c:41:00:00:01"},
                "features": {}, "protocol": 2,
            })
            .to_string(),
        ),
        p if p.starts_with("/v1/art/") => {
            let now = st.art_now.fetch_add(1, Ordering::SeqCst) + 1;
            st.art_peak.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(200)).await;
            st.art_now.fetch_sub(1, Ordering::SeqCst);
            (
                [("content-type", "image/jpeg")],
                b"\xff\xd8\xff\xe0cover".to_vec(),
            )
                .into_response()
        }
        _ => fake_reply(404, json!({ "error": "not found" }).to_string()),
    }
}

/// Records sign-outs.
#[derive(Default)]
pub struct Observer {
    pub signed_out: Mutex<Vec<bool>>,
}

impl SessionObserver for Observer {
    fn on_signed_out(&self, revoked: bool) {
        self.signed_out.lock().unwrap().push(revoked);
    }
}

/// Collects events and states.
#[derive(Default)]
pub struct Collector {
    pub events: Mutex<Vec<ServerEvent>>,
    pub states: Mutex<Vec<EventsState>>,
}

impl EventListener for Collector {
    fn on_event(&self, event: ServerEvent) {
        self.events.lock().unwrap().push(event);
    }
    fn on_state(&self, state: EventsState) {
        self.states.lock().unwrap().push(state);
    }
}

impl Collector {
    pub fn events(&self) -> Vec<ServerEvent> {
        self.events.lock().unwrap().clone()
    }
    pub fn states(&self) -> Vec<EventsState> {
        self.states.lock().unwrap().clone()
    }
    pub fn live_count(&self) -> usize {
        self.states()
            .iter()
            .filter(|s| **s == EventsState::Live)
            .count()
    }
}

/// Poll `cond` until it holds (10 s at most).
pub async fn wait_for(what: &str, cond: impl Fn() -> bool) {
    for _ in 0..1000 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

/// A TCP proxy in front of the gateway whose connections can all be cut at once, or that
/// can be taken down (as a phone in a tunnel: nothing connects until it is back up).
pub struct Proxy {
    pub addr: SocketAddr,
    cut: tokio::sync::broadcast::Sender<()>,
    freeze: tokio::sync::broadcast::Sender<()>,
    pub accepted: Arc<AtomicUsize>,
    down: Arc<std::sync::atomic::AtomicBool>,
    /// Bytes passed from the gateway to the client, when counting (see
    /// [`Proxy::start_counting`]): what a phone would download.
    pub down_bytes: Arc<std::sync::atomic::AtomicU64>,
    /// Each connection, when recording (see [`Proxy::start_recording`]), oldest first.
    pub conns: Arc<Mutex<Vec<Arc<ConnLog>>>>,
}

/// What a client sent on one connection through a recording proxy, and how its side ended.
#[derive(Default)]
pub struct ConnLog {
    pub up: Mutex<Vec<u8>>,
    /// `None` while the client's side is open (or the gateway's side ended first).
    pub end: Mutex<Option<ClientEnd>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientEnd {
    /// An orderly end of the stream (FIN).
    Closed,
    /// The client reset the connection (RST): it went away without closing.
    Reset,
    /// Any other read error.
    Failed,
}

impl ConnLog {
    /// The request line the client opened with.
    pub fn is_player_socket(&self) -> bool {
        self.up.lock().unwrap().starts_with(b"GET /v1/player")
    }

    /// The opcodes of the WebSocket frames the client sent (after its upgrade request).
    pub fn ws_opcodes(&self) -> Vec<u8> {
        client_ws_opcodes(&self.up.lock().unwrap())
    }

    pub fn end(&self) -> Option<ClientEnd> {
        *self.end.lock().unwrap()
    }

    /// The text messages the client sent (unmasked): its sign-in form first.
    pub fn ws_texts(&self) -> Vec<String> {
        client_ws_frames(&self.up.lock().unwrap())
            .into_iter()
            .filter(|(op, _)| *op == 1)
            .map(|(_, p)| String::from_utf8_lossy(&p).into_owned())
            .collect()
    }
}

/// The WebSocket frames (opcode, unmasked payload) in what a client sent on a connection,
/// after its HTTP upgrade request. A frame cut short ends the list.
pub fn client_ws_frames(up: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let Some(start) = up.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Vec::new();
    };
    let mut b = &up[start + 4..];
    let mut frames = Vec::new();
    while b.len() >= 2 {
        let op = b[0] & 0x0f;
        let masked = b[1] & 0x80 != 0;
        let mut len = (b[1] & 0x7f) as usize;
        let mut at: usize = 2;
        if len == 126 {
            if b.len() < 4 {
                break;
            }
            len = usize::from(u16::from_be_bytes([b[2], b[3]]));
            at = 4;
        } else if len == 127 {
            if b.len() < 10 {
                break;
            }
            len = u64::from_be_bytes(b[2..10].try_into().unwrap()) as usize;
            at = 10;
        }
        let mask = if masked {
            if b.len() < at + 4 {
                break;
            }
            let m = [b[at], b[at + 1], b[at + 2], b[at + 3]];
            at += 4;
            Some(m)
        } else {
            None
        };
        if b.len() < at.saturating_add(len) {
            break;
        }
        let mut payload = b[at..at + len].to_vec();
        if let Some(m) = mask {
            for (i, x) in payload.iter_mut().enumerate() {
                *x ^= m[i % 4];
            }
        }
        frames.push((op, payload));
        b = &b[at + len..];
    }
    frames
}

/// The opcodes of the WebSocket frames in what a client sent on a connection (its HTTP
/// upgrade request first): 1 text, 2 binary, 8 close, 9 ping, 10 pong. A frame cut short
/// ends the list.
pub fn client_ws_opcodes(up: &[u8]) -> Vec<u8> {
    let Some(start) = up.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Vec::new();
    };
    let mut b = &up[start + 4..];
    let mut ops = Vec::new();
    while b.len() >= 2 {
        let op = b[0] & 0x0f;
        let mut len = (b[1] & 0x7f) as usize;
        let mut at: usize = 2;
        if len == 126 {
            if b.len() < 4 {
                break;
            }
            len = usize::from(u16::from_be_bytes([b[2], b[3]]));
            at = 4;
        } else if len == 127 {
            if b.len() < 10 {
                break;
            }
            len = u64::from_be_bytes(b[2..10].try_into().unwrap()) as usize;
            at = 10;
        }
        if b[1] & 0x80 != 0 {
            at += 4;
        }
        if b.len() < at.saturating_add(len) {
            break;
        }
        ops.push(op);
        b = &b[at + len..];
    }
    ops
}

/// Copy `from` to `to`, replacing `find` with `replace` (same length) within each piece.
async fn copy_rewriting(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    rewrite: Option<(Vec<u8>, Vec<u8>)>,
    counter: Option<Arc<std::sync::atomic::AtomicU64>>,
    log: Option<Arc<ConnLog>>,
) {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let read = from.read(&mut buf).await;
        if let Some(log) = &log {
            match &read {
                Ok(0) => *log.end.lock().unwrap() = Some(ClientEnd::Closed),
                Ok(n) => log.up.lock().unwrap().extend_from_slice(&buf[..*n]),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {
                    *log.end.lock().unwrap() = Some(ClientEnd::Reset)
                }
                Err(_) => *log.end.lock().unwrap() = Some(ClientEnd::Failed),
            }
        }
        let n = match read {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        if let Some((find, replace)) = &rewrite {
            let mut i = 0;
            while i + find.len() <= n {
                if &buf[i..i + find.len()] == find.as_slice() {
                    buf[i..i + find.len()].copy_from_slice(replace);
                    i += find.len();
                } else {
                    i += 1;
                }
            }
        }
        if to.write_all(&buf[..n]).await.is_err() {
            return;
        }
        if let Some(c) = &counter {
            c.fetch_add(n as u64, Ordering::SeqCst);
        }
    }
}

impl Proxy {
    pub async fn start(target: SocketAddr) -> Proxy {
        Self::start_rewriting(target, None).await
    }

    /// A proxy that also replaces `find` with `replace` (the same length) in what the
    /// gateway sends: to make it look like an older gateway.
    /// A proxy that counts the bytes the gateway sends ([`Proxy::down_bytes`]).
    pub async fn start_counting(target: SocketAddr) -> Proxy {
        Self::start_with(target, None, None, true).await
    }

    /// A proxy that keeps what each client sends and how its side ends ([`Proxy::conns`]):
    /// to tell a clean WebSocket close from a reset.
    pub async fn start_recording(target: SocketAddr) -> Proxy {
        Self::start_full(target, None, None, false, true).await
    }

    /// A counting proxy that hides `?limit=` from the gateway (renamed, so it is ignored):
    /// a gateway that sends more than it was asked for.
    pub async fn start_ignoring_limit(target: SocketAddr) -> Proxy {
        let up = Some((b"limit=".to_vec(), b"limix=".to_vec()));
        Self::start_with(target, None, up, true).await
    }

    pub async fn start_rewriting(target: SocketAddr, rewrite: Option<(Vec<u8>, Vec<u8>)>) -> Proxy {
        Self::start_with(target, rewrite, None, false).await
    }

    /// `rewrite` applies to what the gateway sends, `up` to what the client sends.
    async fn start_with(
        target: SocketAddr,
        rewrite: Option<(Vec<u8>, Vec<u8>)>,
        up: Option<(Vec<u8>, Vec<u8>)>,
        count: bool,
    ) -> Proxy {
        Self::start_full(target, rewrite, up, count, false).await
    }

    async fn start_full(
        target: SocketAddr,
        rewrite: Option<(Vec<u8>, Vec<u8>)>,
        up: Option<(Vec<u8>, Vec<u8>)>,
        count: bool,
        record: bool,
    ) -> Proxy {
        for (a, b) in rewrite.iter().chain(up.iter()) {
            assert_eq!(a.len(), b.len());
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (cut, _) = tokio::sync::broadcast::channel::<()>(4);
        let (freeze, _) = tokio::sync::broadcast::channel::<()>(4);
        let accepted = Arc::new(AtomicUsize::new(0));
        let down = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let down_bytes = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (c, f, a, d) = (cut.clone(), freeze.clone(), accepted.clone(), down.clone());
        let counter = count.then(|| down_bytes.clone());
        let conns: Arc<Mutex<Vec<Arc<ConnLog>>>> = Arc::default();
        let logs = conns.clone();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                a.fetch_add(1, Ordering::SeqCst);
                if d.load(Ordering::SeqCst) {
                    drop(client); // no network: nothing gets through
                    continue;
                }
                let mut stop = c.subscribe();
                let mut frozen = f.subscribe();
                let rewrite = rewrite.clone();
                let up = up.clone();
                let counter = counter.clone();
                let log: Option<Arc<ConnLog>> = record.then(|| {
                    let log = Arc::new(ConnLog::default());
                    logs.lock().unwrap().push(log.clone());
                    log
                });
                tokio::spawn(async move {
                    let Ok(mut upstream) = tokio::net::TcpStream::connect(target).await else {
                        return;
                    };
                    if log.is_some() {
                        // Both ways to the end: the client is still heard after the
                        // gateway's side has closed (its answer to a close frame).
                        let (cr, cw) = client.into_split();
                        let (ur, uw) = upstream.into_split();
                        tokio::select! {
                            _ = async {
                                tokio::join!(
                                    copy_rewriting(cr, uw, None, None, log),
                                    copy_rewriting(ur, cw, None, None, None),
                                )
                            } => {}
                            _ = stop.recv() => {}
                        }
                        return;
                    }
                    if rewrite.is_some() || up.is_some() || counter.is_some() {
                        let (cr, cw) = client.into_split();
                        let (ur, uw) = upstream.into_split();
                        tokio::select! {
                            _ = copy_rewriting(cr, uw, up, None, None) => {}
                            _ = copy_rewriting(ur, cw, rewrite, counter, None) => {}
                            _ = stop.recv() => {}
                        }
                        return;
                    }
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut client, &mut upstream) => {}
                        _ = stop.recv() => {}
                        _ = frozen.recv() => {
                            // Nothing more gets through, but both ends stay open, as when a
                            // phone's network changes under a connection.
                            let _ = stop.recv().await;
                            drop((client, upstream));
                        }
                    }
                });
            }
        });
        Proxy {
            addr,
            cut,
            freeze,
            accepted,
            down,
            down_bytes,
            conns,
        }
    }

    /// The player-socket connections so far, oldest first (when recording).
    pub fn player_sockets(&self) -> Vec<Arc<ConnLog>> {
        self.conns
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.is_player_socket())
            .cloned()
            .collect()
    }

    /// Drop every open connection (as a phone losing its network would).
    pub fn cut_all(&self) {
        let _ = self.cut.send(());
    }

    /// Take the network down (every connection is cut, and new ones are dropped at once)
    /// or bring it back.
    pub fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
        if down {
            self.cut_all();
        }
    }

    /// Stop every open connection passing anything, without closing it (as when a phone's
    /// network changes under it). New connections still work.
    pub fn freeze_all(&self) {
        let _ = self.freeze.send(());
    }

    pub fn server(&self) -> Arc<Server> {
        Server::new(format!("http://{}", self.addr)).unwrap()
    }
}

/// What a [`StreamProxy`] does with one `/v1/stream/` request.
#[derive(Debug, Clone)]
pub enum StreamAct {
    /// Pass it to the gateway and the answer back, as it is (a gateway error mid-body stays
    /// an error).
    Pass,
    /// Pass it on, but end the answer cleanly after this many body bytes, as a proxy that
    /// turns the gateway's deliberate mid-stream end into a clean one (issue #12).
    CleanEndAfter(u64),
    /// Answer with this status and no body, without asking the gateway.
    Refuse(u16),
    /// Close the connection at once (a network error).
    Drop,
    /// Answer 200 with this body, ending cleanly, without asking the gateway.
    Reply(Vec<u8>),
}

/// One `/v1/stream/` request through a [`StreamProxy`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamHit {
    /// The request target (path and query).
    pub target: String,
    /// The status the client got (0: none, the connection was closed).
    pub status: u16,
    /// Body bytes the client got.
    pub bytes: u64,
    /// The body ended cleanly (its last chunk), not by the connection closing.
    pub clean: bool,
}

/// An HTTP-aware proxy in front of the gateway that does to each `/v1/stream/` request what
/// [`StreamProxy::plan`] says (in order; [`StreamAct::Pass`] once it runs out) and records
/// it. Every other request passes unchanged; WebSocket upgrades are piped both ways.
/// Requests are made `Connection: close`, so each connection carries exactly one.
pub struct StreamProxy {
    pub addr: SocketAddr,
    pub plan: Arc<Mutex<std::collections::VecDeque<StreamAct>>>,
    pub hits: Arc<Mutex<Vec<StreamHit>>>,
}

/// Read from `r` until a blank line ends an HTTP head: (head, bytes read past it).
async fn read_head<R: tokio::io::AsyncRead + Unpin>(r: &mut R) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut piece = [0u8; 8192];
    loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(i + 4);
            return Some((String::from_utf8_lossy(&buf).into_owned(), rest));
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
        let n = r.read(&mut piece).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&piece[..n]);
    }
}

/// `head` with its `Connection` headers replaced by `Connection: close`.
fn closing(head: &str) -> String {
    let mut out = String::new();
    for line in head.trim_end_matches("\r\n").split("\r\n") {
        if !line.to_ascii_lowercase().starts_with("connection:") {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    out.push_str("Connection: close\r\n\r\n");
    out
}

/// A buffered reader of what the gateway sends, starting with `pending`.
struct Upstream {
    r: tokio::net::tcp::OwnedReadHalf,
    pending: Vec<u8>,
}

impl Upstream {
    async fn fill(&mut self) -> bool {
        let mut piece = [0u8; 16 * 1024];
        match self.r.read(&mut piece).await {
            Ok(n) if n > 0 => {
                self.pending.extend_from_slice(&piece[..n]);
                true
            }
            _ => false,
        }
    }
    async fn line(&mut self) -> Option<String> {
        loop {
            if let Some(i) = self.pending.windows(2).position(|w| w == b"\r\n") {
                let line = String::from_utf8_lossy(&self.pending[..i]).into_owned();
                self.pending.drain(..i + 2);
                return Some(line);
            }
            if self.pending.len() > 4096 || !self.fill().await {
                return None;
            }
        }
    }
    async fn take(&mut self, n: usize) -> Option<Vec<u8>> {
        while self.pending.len() < n {
            if !self.fill().await {
                return None;
            }
        }
        Some(self.pending.drain(..n).collect())
    }
}

impl StreamProxy {
    pub async fn start(target: SocketAddr) -> StreamProxy {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let plan: Arc<Mutex<std::collections::VecDeque<StreamAct>>> = Arc::default();
        let hits: Arc<Mutex<Vec<StreamHit>>> = Arc::default();
        let (p, h) = (plan.clone(), hits.clone());
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let (p, h) = (p.clone(), h.clone());
                tokio::spawn(async move {
                    Self::serve(client, target, p, h).await;
                });
            }
        });
        StreamProxy { addr, plan, hits }
    }

    pub fn server(&self) -> Arc<Server> {
        Server::new(format!("http://{}", self.addr)).unwrap()
    }

    /// Queue what to do with the next stream requests.
    pub fn then(&self, acts: impl IntoIterator<Item = StreamAct>) {
        self.plan.lock().unwrap().extend(acts);
    }

    pub fn hits(&self) -> Vec<StreamHit> {
        self.hits.lock().unwrap().clone()
    }

    async fn serve(
        mut client: tokio::net::TcpStream,
        target: SocketAddr,
        plan: Arc<Mutex<std::collections::VecDeque<StreamAct>>>,
        hits: Arc<Mutex<Vec<StreamHit>>>,
    ) {
        let Some((head, rest)) = read_head(&mut client).await else {
            return;
        };
        let request_target = head.split(' ').nth(1).unwrap_or("").to_string();
        let upgrade = head.to_ascii_lowercase().contains("\r\nupgrade:");
        let Ok(mut upstream) = tokio::net::TcpStream::connect(target).await else {
            return;
        };
        if upgrade || !request_target.starts_with("/v1/stream/") {
            let head = if upgrade { head } else { closing(&head) };
            if upstream.write_all(head.as_bytes()).await.is_err()
                || upstream.write_all(&rest).await.is_err()
            {
                return;
            }
            let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            return;
        }
        let act = plan.lock().unwrap().pop_front().unwrap_or(StreamAct::Pass);
        let mut hit = StreamHit {
            target: request_target,
            status: 0,
            bytes: 0,
            clean: false,
        };
        let record = |hit: StreamHit| hits.lock().unwrap().push(hit);
        let limit = match act {
            StreamAct::Drop => return record(hit),
            StreamAct::Refuse(status) => {
                let answer = format!(
                    "HTTP/1.1 {status} Refused\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                );
                if client.write_all(answer.as_bytes()).await.is_ok() {
                    hit.status = status;
                    hit.clean = true;
                }
                return record(hit);
            }
            StreamAct::Reply(body) => {
                let mut answer = b"HTTP/1.1 200 OK\r\ncontent-type: audio/flac\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n".to_vec();
                if !body.is_empty() {
                    answer.extend_from_slice(format!("{:x}\r\n", body.len()).as_bytes());
                    answer.extend_from_slice(&body);
                    answer.extend_from_slice(b"\r\n");
                }
                answer.extend_from_slice(b"0\r\n\r\n");
                if client.write_all(&answer).await.is_ok() {
                    hit.status = 200;
                    hit.bytes = body.len() as u64;
                    hit.clean = true;
                }
                let _ = client.shutdown().await;
                return record(hit);
            }
            StreamAct::Pass => u64::MAX,
            StreamAct::CleanEndAfter(n) => n,
        };
        if upstream.write_all(closing(&head).as_bytes()).await.is_err() {
            return record(hit);
        }
        let (r, _w) = upstream.into_split();
        let mut up = Upstream {
            r,
            pending: Vec::new(),
        };
        // The answer's head, passed on as it is.
        let mut head = String::new();
        loop {
            let Some(line) = up.line().await else {
                return record(hit);
            };
            let done = line.is_empty();
            head.push_str(&line);
            head.push_str("\r\n");
            if done {
                break;
            }
        }
        hit.status = head
            .split(' ')
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if client.write_all(head.as_bytes()).await.is_err() {
            return record(hit);
        }
        if !head
            .to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
        {
            // Not a stream body (an error answer): the rest as it is.
            let _ = client.write_all(&up.pending).await;
            let (mut r, mut c) = (up.r, client);
            let _ = tokio::io::copy(&mut r, &mut c).await;
            hit.clean = true;
            return record(hit);
        }
        // The chunked body, re-chunked, until the gateway's last chunk or the limit.
        loop {
            let Some(size) = up.line().await else {
                // The gateway's side broke mid-body: so does the client's.
                return record(hit);
            };
            let Ok(size) = u64::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16)
            else {
                return record(hit);
            };
            if size == 0 {
                break;
            }
            let Some(mut data) = up.take(size as usize).await else {
                return record(hit);
            };
            if up.take(2).await.is_none() {
                return record(hit);
            }
            let room = limit - hit.bytes;
            let cut = (data.len() as u64) >= room;
            data.truncate(room.min(data.len() as u64) as usize);
            if !data.is_empty() {
                let mut piece = format!("{:x}\r\n", data.len()).into_bytes();
                piece.extend_from_slice(&data);
                piece.extend_from_slice(b"\r\n");
                if client.write_all(&piece).await.is_err() {
                    return record(hit);
                }
                hit.bytes += data.len() as u64;
            }
            if cut {
                break;
            }
        }
        if client.write_all(b"0\r\n\r\n").await.is_ok() {
            hit.clean = true;
        }
        let _ = client.shutdown().await;
        record(hit);
    }
}

/// Decode base32 (RFC 4648, no padding), for TOTP secrets.
pub fn base32_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0u64, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'2'..=b'7' => c - b'2' + 26,
            _ => panic!("bad base32"),
        } as u64;
        buffer = (buffer << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

/// The TOTP code `steps_ahead` steps from now.
pub fn totp_code(secret_b32: &str, steps_ahead: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let step = now / anywhere_gateway::totp::STEP_SECS + steps_ahead;
    format!(
        "{:06}",
        anywhere_gateway::totp::code_at(&base32_decode(secret_b32), step)
    )
}
