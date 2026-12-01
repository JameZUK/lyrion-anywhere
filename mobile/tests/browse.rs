//! Browsing (genres, years, folders, favourites, playlists, virtual libraries) and LMS menus
//! (apps, radio, plugins, "More…") against the real gateway: every command the app builds
//! must pass its allow-list, menu actions must be ones LMS offered, and anything else must be
//! refused before it reaches LMS.

mod common;

use anywhere_mobile::{AlbumInfo, Art, ArtistInfo, Discovery, RadioSeed};
use anywhere_mobile::{
    AlbumSort, ApiError, ArtistRole, FolderKind, InfoKind, LibraryFilter, MenuAction, MenuItemKind,
    MenuOutcome, MenuParam, Menus, MusicLibrary, Placement, Players, SearchKind, Selection,
    Suitability, TopResult, app_menu, info_menu,
};
use common::*;
use serde_json::{Value, json};

fn calls_since(h: &Harness, before: usize) -> Vec<Value> {
    h.lms.rpc_calls()[before..].to_vec()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_browse_command_passes_the_allow_list() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let me = s.current().unwrap().device.player_id;
    let lib = MusicLibrary::new(s.clone());
    let players = Players::new(s.clone());

    let everything = LibraryFilter {
        genre_id: Some(4),
        year: Some(1999),
        artist_id: Some(3),
        compilation: Some(true),
        role: Some(ArtistRole::AlbumArtist),
        library_id: Some("ab12".into()),
    };
    for sort in [
        AlbumSort::Title,
        AlbumSort::Artist,
        AlbumSort::Year,
        AlbumSort::Newest,
        AlbumSort::Random,
    ] {
        lib.albums(0, 120, sort, Some("live".into()), everything.clone())
            .await
            .unwrap();
    }
    for role in [
        ArtistRole::AlbumArtist,
        ArtistRole::Artist,
        ArtistRole::Composer,
        ArtistRole::Conductor,
        ArtistRole::Band,
        ArtistRole::TrackArtist,
    ] {
        let f = LibraryFilter {
            role: Some(role),
            genre_id: Some(4),
            library_id: Some("ab12".into()),
            ..Default::default()
        };
        lib.artists(0, 200, None, f).await.unwrap();
        assert!(lib.has_role(role, Some("ab12".into())).await.unwrap());
        lib.artist_albums(3, Some(role)).await.unwrap();
    }
    let compilations = LibraryFilter {
        compilation: Some(true),
        ..Default::default()
    };
    lib.albums(0, 120, AlbumSort::Title, None, compilations)
        .await
        .unwrap();

    let genres = lib
        .genres(0, 100, Some("ab12".into()), Some("ja".into()))
        .await
        .unwrap();
    assert_eq!(genres.items[0].name, "Jazz");
    assert_eq!(lib.genre(4).await.unwrap().unwrap().name, "Jazz");
    assert_eq!(
        lib.years(0, 100, None).await.unwrap().items,
        vec![2001, 1999]
    );
    lib.years(0, 100, Some("ab12".into())).await.unwrap();

    let top = lib.music_folder(0, 200, None).await.unwrap();
    assert_eq!(top.items[0].kind, FolderKind::Folder);
    assert_eq!(top.items[1].duration.as_deref(), Some("1:01"));
    lib.music_folder(0, 200, Some(12)).await.unwrap();

    let libs = lib.libraries().await.unwrap();
    assert_eq!(libs[0].id, "ab12");
    assert_eq!(libs[0].name, "Classical");

    let fav = lib.favourites(0, 500, None).await.unwrap();
    assert_eq!(fav.items.len(), 2);
    assert!(fav.items[1].is_folder);
    lib.favourites(0, 500, Some("f0.1".into())).await.unwrap();

    players.sync_groups().await.unwrap();
    let pl = lib.playlists(0, 100).await.unwrap();
    assert_eq!(pl.items[0].name, "Road trip");
    assert_eq!(lib.playlist_tracks(5).await.unwrap()[0].title, "One");

    for sel in [
        Selection::Playlist { id: 5 },
        Selection::Genre { id: 4 },
        Selection::Year { year: 1999 },
        Selection::Year { year: 0 },
        Selection::Folder { id: 12 },
    ] {
        for placement in [
            Placement::PlayNow,
            Placement::PlayNext,
            Placement::AddToQueue,
        ] {
            players
                .enqueue(me.clone(), sel, placement, None)
                .await
                .unwrap();
        }
    }
    for placement in [
        Placement::PlayNow,
        Placement::PlayNext,
        Placement::AddToQueue,
    ] {
        players
            .play_favourite(me.clone(), "f0.0".into(), placement)
            .await
            .unwrap();
    }

    let calls = h.lms.rpc_calls();
    for want in [
        json!([
            "",
            [
                "albums",
                "0",
                "120",
                "tags:aljySw",
                "sort:new",
                "search:live",
                "genre_id:4",
                "year:1999",
                "artist_id:3",
                "compilation:1",
                "role_id:ALBUMARTIST",
                "library_id:ab12"
            ]
        ]),
        json!(["", ["musicfolder", "0", "200", "folder_id:12", "tags:cdt"]]),
        json!([me, ["playlistcontrol", "cmd:load", "year:0"]]),
        json!([me, ["favorites", "playlist", "insert", "item_id:f0.0"]]),
    ] {
        assert!(calls.contains(&want), "{want} not sent");
    }
    // The file's path in the folder listing never reaches the app.
    assert!(!format!("{top:?}").contains("/srv/"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn apps_radio_and_plugins_open_through_the_gateway() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let me = s.current().unwrap().device.player_id;
    let menus = Menus::new(s.clone());

    let apps = menus.apps().await.unwrap();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].cmd, "someapp");
    assert_eq!(
        apps[0].icon.as_deref(),
        Some("plugins/SomeApp/html/images/icon.png")
    );
    let radios = menus.radios().await.unwrap();
    assert_eq!(radios[0].cmd, "someradio");

    // Plugins from the home menu, except what is listed as an app already.
    let plugins = menus
        .plugins(me.clone(), vec!["someapp".into()])
        .await
        .unwrap();
    let ids: Vec<&str> = plugins.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["randomplay", "pluginSomePlugin"]);
    assert_eq!(plugins[0].children[0].kind, MenuItemKind::Action);

    // An app's top menu, then its search box, then something to play.
    let top = menus
        .open(me.clone(), apps[0].menu.clone(), 0, 100, None)
        .await
        .unwrap();
    assert_eq!(top.items[0].kind, MenuItemKind::Search);
    assert_eq!(top.items[1].kind, MenuItemKind::Playable);
    let search = top.items[0].go.clone().unwrap();
    menus
        .open(me.clone(), search.clone(), 0, 100, Some("abba gold".into()))
        .await
        .unwrap();
    let play = top.items[1].play.clone().unwrap();
    // (The fake LMS answers every command of the app with its menu.)
    assert!(matches!(
        menus.run(me.clone(), play, None).await.unwrap(),
        MenuOutcome::Menu { .. }
    ));

    // A plugin entry's menu, and its suitability (it only says it needs setting up).
    let plugin = plugins[1].go.clone().unwrap();
    assert_eq!(
        menus.probe(me.clone(), plugin).await,
        Suitability::NeedsSetup {
            message: "Log in to Some Plugin in its settings".into()
        }
    );
    assert_eq!(
        menus.probe(me.clone(), apps[0].menu.clone()).await,
        Suitability::Usable
    );
    // A random-mix entry runs a learned action.
    let mix = plugins[0].children[0].go.clone().unwrap();
    menus.run(me.clone(), mix, None).await.unwrap();

    let calls = h.lms.rpc_calls();
    assert!(calls.contains(&json!([
        me,
        [
            "someapp",
            "items",
            "0",
            "100",
            "item_id:0",
            "menu:someapp",
            "search:abba gold"
        ]
    ])));
    assert!(calls.contains(&json!([me, ["someapp", "playlist", "play", "item_id:1"]])));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn context_menus_offer_plugin_actions_and_never_paths() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let me = s.current().unwrap().device.player_id;
    let menus = Menus::new(s.clone());

    for (kind, id) in [
        (InfoKind::Track, 7),
        (InfoKind::Album, 7),
        (InfoKind::Artist, 3),
        (InfoKind::Genre, 4),
        (InfoKind::Year, 1999),
        (InfoKind::Folder, 12),
        (InfoKind::Playlist, 5),
    ] {
        let page = menus
            .open(me.clone(), info_menu(kind, id).unwrap(), 0, 100, None)
            .await
            .unwrap();
        // The gateway drops the file's location; the rest arrives.
        assert_eq!(page.items.len(), 5, "{kind:?}");
        assert!(page.items.iter().all(|i| !i.text.contains("/srv/")));
    }
    let page = menus
        .open(
            me.clone(),
            info_menu(InfoKind::Track, 7).unwrap(),
            0,
            100,
            None,
        )
        .await
        .unwrap();
    assert_eq!(page.items[0].kind, MenuItemKind::Folder);
    assert_eq!(page.items[2].kind, MenuItemKind::Text);
    // "More like this" (a plugin's action) runs through the gateway's learned actions.
    let like = page.items[1].go.clone().unwrap();
    assert_eq!(like.next_window.as_deref(), Some("nowPlaying"));
    let before = h.lms.rpc_calls().len();
    menus.run(me.clone(), like, None).await.unwrap();
    // Only that reached LMS (besides the gateway refreshing its list of apps).
    let sent: Vec<Value> = calls_since(&h, before)
        .into_iter()
        .filter(|c| !matches!(c[1][0].as_str(), Some("apps" | "radios")))
        .collect();
    assert_eq!(sent, vec![json!([me, ["someplugin", "mix", "track_id:7"]])]);
    // A library link from the menu opens as a menu.
    let link = page.items[0].go.clone().unwrap();
    menus.open(me.clone(), link, 0, 100, None).await.unwrap();
}

/// Actions LMS never offered, or offered ones changed, are refused by the gateway; malformed
/// ones never leave the device.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forged_menu_actions_are_refused() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let me = s.current().unwrap().device.player_id;
    let menus = Menus::new(s.clone());
    // Learn the context menu's actions first.
    let page = menus
        .open(
            me.clone(),
            info_menu(InfoKind::Track, 7).unwrap(),
            0,
            100,
            None,
        )
        .await
        .unwrap();
    let like = page.items[1].go.clone().unwrap();

    let before = h.lms.rpc_calls().len();
    let forged = [
        // Never offered.
        MenuAction {
            cmd: vec!["someplugin".into(), "wipe".into()],
            params: vec![],
            next_window: None,
            opens_menu: false,
            needs_input: false,
        },
        // Offered, but for another track.
        MenuAction {
            params: vec![MenuParam {
                key: "track_id".into(),
                value: "8".into(),
            }],
            ..like.clone()
        },
        // An extra parameter.
        MenuAction {
            params: vec![
                MenuParam {
                    key: "track_id".into(),
                    value: "7".into(),
                },
                MenuParam {
                    key: "folder".into(),
                    value: "x".into(),
                },
            ],
            ..like.clone()
        },
        // Server administration, whatever a menu says.
        MenuAction {
            cmd: vec!["pref".into(), "audiodir".into()],
            params: vec![],
            next_window: None,
            opens_menu: false,
            needs_input: false,
        },
    ];
    for a in forged {
        assert!(
            matches!(
                menus.run(me.clone(), a.clone(), None).await,
                Err(ApiError::Forbidden { .. })
            ),
            "{a:?} was not refused"
        );
    }
    // An app the gateway doesn't know.
    assert!(matches!(
        menus
            .open(
                me.clone(),
                app_menu("unknownapp".into()).unwrap(),
                0,
                10,
                None
            )
            .await,
        Err(ApiError::Forbidden { .. })
    ));
    for call in calls_since(&h, before) {
        let cmd = call[1][0].as_str().unwrap_or("");
        assert!(
            matches!(cmd, "apps" | "radios" | "menu"),
            "{call} reached LMS"
        );
    }

    // Malformed: refused on the device.
    let before = h.lms.rpc_calls().len();
    let url = MenuAction {
        params: vec![MenuParam {
            key: "url".into(),
            value: "file:///srv/music".into(),
        }],
        ..like.clone()
    };
    assert!(matches!(
        menus.run(me.clone(), url, None).await,
        Err(ApiError::InvalidInput { .. })
    ));
    assert!(matches!(
        menus.run("../x".into(), like.clone(), None).await,
        Err(ApiError::InvalidInput { .. })
    ));
    assert!(matches!(
        menus.open(me.clone(), like, 0, 10, None).await,
        Err(ApiError::InvalidInput { .. })
    ));
    assert!(
        calls_since(&h, before)
            .iter()
            .all(|c| c[1][0] != "someplugin"),
        "a malformed action reached LMS"
    );
    // A listener may not control someone else's player through menus either.
    assert!(matches!(
        menus
            .open(
                HOME_PLAYER.into(),
                info_menu(InfoKind::Track, 7).unwrap(),
                0,
                10,
                None
            )
            .await,
        Err(ApiError::Forbidden { .. })
    ));
}

/// "Start radio" and "More like this" through the real gateway: AudioMuse-AI's entries are
/// found in the item's context menu and run as offered; Don't Stop The Music is read and
/// switched on with a strict provider; another account's player is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn discovery_runs_through_the_gateway() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let me = s.current().unwrap().device.player_id;
    let d = Discovery::new(s.clone());
    let menus = Menus::new(s.clone());

    let dstm = d.dont_stop_the_music(me.clone()).await.unwrap();
    assert_eq!(dstm.current, None);
    assert_eq!(dstm.providers.len(), 2);

    let o = d
        .options(me.clone(), RadioSeed::Track { id: 7 }, None)
        .await
        .unwrap();
    let plan = o.radio.clone().expect("radio offered");
    assert_eq!(plan.mix_label.as_deref(), Some("Instant mix"));
    // Off, so the similarity provider is chosen and switched on.
    assert_eq!(plan.dstm.as_ref().unwrap().token, "PLUGIN_DSTM_SIMILAR");
    assert!(plan.enable_dstm);
    assert_eq!(o.more_like_this_label.as_deref(), Some("Similar tracks"));

    // "More like this": AudioMuse-AI's list opens as offered.
    let shelf = menus
        .open(me.clone(), o.more_like_this.clone().unwrap(), 0, 20, None)
        .await
        .unwrap();
    assert_eq!(shelf.items.len(), 2);
    assert_eq!(shelf.items[0].text, "Two\nArtist");

    let before = h.lms.rpc_calls().len();
    d.start_radio(me.clone(), RadioSeed::Track { id: 7 }, plan.clone())
        .await
        .unwrap();
    let sent: Vec<Value> = calls_since(&h, before)
        .into_iter()
        .filter(|c| !matches!(c[1][0].as_str(), Some("apps" | "radios")))
        .collect();
    assert_eq!(
        sent,
        vec![
            json!([
                me,
                [
                    "playerpref",
                    "plugin.dontstopthemusic:provider",
                    "PLUGIN_DSTM_SIMILAR"
                ]
            ]),
            json!([me, ["audiomuseai", "mix", "track_id:7"]]),
        ]
    );

    // Without a mix (DSTM only): the item itself plays.
    let mut plain = plan.clone();
    plain.mix = None;
    plain.enable_dstm = false;
    let before = h.lms.rpc_calls().len();
    d.start_radio(me.clone(), RadioSeed::Album { id: 7 }, plain)
        .await
        .unwrap();
    let sent: Vec<Value> = calls_since(&h, before)
        .into_iter()
        .filter(|c| !matches!(c[1][0].as_str(), Some("apps" | "radios")))
        .collect();
    assert_eq!(
        sent,
        vec![json!([me, ["playlistcontrol", "cmd:load", "album_id:7"]])]
    );

    // A forged plan never reaches LMS: a mix LMS didn't offer is refused by the gateway,
    // and a malformed provider never leaves the device.
    let mut forged = plan.clone();
    forged.mix.as_mut().unwrap().cmd = vec!["audiomuseai".into(), "wipe".into()];
    forged.enable_dstm = false;
    assert!(
        d.start_radio(me.clone(), RadioSeed::Track { id: 7 }, forged)
            .await
            .is_err()
    );
    let mut bad = plan.clone();
    bad.dstm.as_mut().unwrap().token = "PLUGIN X".into();
    let before = h.lms.rpc_calls().len();
    assert!(
        d.start_radio(me.clone(), RadioSeed::Track { id: 7 }, bad)
            .await
            .is_err()
    );
    assert!(
        calls_since(&h, before)
            .iter()
            .all(|c| matches!(c[1][0].as_str(), Some("apps" | "radios")))
    );

    // Another player (not this account's): refused.
    assert!(
        d.options(HOME_PLAYER.into(), RadioSeed::Track { id: 7 }, None)
            .await
            .is_err()
    );
    assert!(d.dont_stop_the_music(HOME_PLAYER.into()).await.is_none());
}

/// Wave 2 part 2 (docs/plans/wave2-design.md §3): credits, "Appears as", the A–Z indexes,
/// grouped search and the queue's extra tags all pass the real gateway's allow-list and
/// read back from LMS's shapes; bad input is refused before anything is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn credits_indexes_and_search_pass_the_allow_list() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let me = s.current().unwrap().device.player_id;
    let lib = MusicLibrary::new(s.clone());
    let players = Players::new(s.clone());

    // Track credits, by role, each followable by id.
    let credits = lib.track_credits(1).await.unwrap();
    let got: Vec<(ArtistRole, &str, Option<i64>)> = credits
        .iter()
        .map(|c| (c.role, c.name.as_str(), c.artist_id))
        .collect();
    assert_eq!(
        got,
        vec![
            (ArtistRole::AlbumArtist, "Example Ensemble", Some(3)),
            (ArtistRole::Artist, "Singer One", Some(21)),
            (ArtistRole::Artist, "Singer Two", Some(22)),
            (ArtistRole::Composer, "Some Composer", Some(41)),
            (ArtistRole::Conductor, "A Conductor", Some(51)),
        ]
    );
    assert!(!format!("{credits:?}").contains("/srv/"));

    // "Appears as": only the roles with albums, in order.
    let roles = lib.role_counts(3, Some("ab12".into())).await.unwrap();
    let roles: Vec<(ArtistRole, u32)> = roles.iter().map(|r| (r.role, r.albums)).collect();
    assert_eq!(
        roles,
        vec![(ArtistRole::Composer, 12), (ArtistRole::Conductor, 3)]
    );
    // Following a credit: that contributor's albums in that role.
    lib.artist_albums(41, Some(ArtistRole::Composer))
        .await
        .unwrap();

    // The A–Z indexes, as offsets.
    let filter = LibraryFilter {
        compilation: Some(true),
        library_id: Some("ab12".into()),
        ..Default::default()
    };
    let idx = lib.album_index(filter).await.unwrap();
    let offsets: Vec<(&str, u32, u32)> = idx
        .iter()
        .map(|e| (e.key.as_str(), e.offset, e.count))
        .collect();
    assert_eq!(offsets, vec![("A", 0, 2), ("B", 2, 1), ("Ö", 3, 3)]);
    let artists = LibraryFilter {
        role: Some(ArtistRole::AlbumArtist),
        ..Default::default()
    };
    assert_eq!(lib.artist_index(artists).await.unwrap().len(), 3);

    // Grouped search: counts, the top result, and each type paged on its own.
    let r = lib.search("artist".into(), 5).await.unwrap();
    assert_eq!(
        (r.artists_total, r.albums_total, r.tracks_total),
        (1, 4, 30)
    );
    assert_eq!(
        r.top,
        Some(TopResult {
            kind: SearchKind::Artist,
            index: 0
        })
    );
    assert!(!format!("{r:?}").contains("/srv/"));
    let tracks = lib.search_tracks("blue".into(), 50, 50).await.unwrap();
    assert_eq!(tracks.total, 2);
    let pl = lib.search_playlists("road".into(), 0, 20).await.unwrap();
    assert_eq!(pl.items[0].name, "Road trip");

    // The queue as listed, with album ids and track and disc numbers.
    players.queue(me.clone(), 0, 200).await.unwrap();

    let calls = h.lms.rpc_calls();
    for want in [
        json!(["", ["titles", "0", "1", "track_id:1", "tags:AS"]]),
        json!([
            "",
            [
                "albums",
                "0",
                "1",
                "artist_id:3",
                "role_id:COMPOSER",
                "library_id:ab12"
            ]
        ]),
        json!([
            "",
            [
                "albums",
                "0",
                "1",
                "tags:Z",
                "sort:album",
                "compilation:1",
                "library_id:ab12"
            ]
        ]),
        json!(["", ["artists", "0", "1", "tags:Z", "role_id:ALBUMARTIST"]]),
        json!(["", ["search", "0", "5", "term:artist", "extended:1"]]),
        json!([
            "",
            [
                "titles",
                "50",
                "50",
                "tags:adtlcJKjegiqosITy",
                "search:blue"
            ]
        ]),
        json!(["", ["playlists", "0", "20", "search:road"]]),
        json!([me, ["status", "0", "200", "tags:alcdJKjetib"]]),
    ] {
        assert!(calls.contains(&want), "{want} not sent");
    }

    // Bad input never leaves the device.
    let before = h.lms.rpc_calls().len();
    assert!(matches!(
        lib.track_credits(0).await,
        Err(ApiError::InvalidInput { .. })
    ));
    assert!(lib.role_counts(-3, None).await.is_err());
    assert!(lib.role_counts(3, Some("../x".into())).await.is_err());
    assert!(lib.search_tracks("  ".into(), 0, 10).await.is_err());
    assert!(lib.search_playlists("\u{0}".into(), 0, 10).await.is_err());
    let hostile = LibraryFilter {
        library_id: Some("ab12 library_id:cd".into()),
        ..Default::default()
    };
    assert!(lib.album_index(hostile.clone()).await.is_err());
    assert!(lib.artist_index(hostile).await.is_err());
    assert_eq!(h.lms.rpc_calls().len(), before, "nothing was sent");
}

/// "Search on <app>" through the real gateway: the apps with a search box are found from
/// their own top menus; the text goes only as that box's `search:` value; text the gateway
/// refuses (paths, local addresses) never reaches LMS; empty text and bad players never leave
/// the device; and an app reserved for admins is neither listed nor searchable by a listener.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_on_apps_through_the_gateway() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let me = s.current().unwrap().device.player_id;
    let menus = Menus::new(s.clone());

    let mut listed = menus.apps().await.unwrap();
    listed.extend(menus.radios().await.unwrap());
    // Nonsense handed in is skipped (or refused by the gateway) and never searchable.
    let mut forged = listed[0].clone();
    forged.cmd = "../x".into();
    let mut unknown = listed[0].clone();
    unknown.cmd = "unknownapp".into();
    let mut all = listed.clone();
    all.extend([forged, unknown, listed[0].clone()]);
    let found = menus.searchable(me.clone(), all).await.unwrap();
    // Some App has a search box; Some Radio's menu has none.
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].cmd, "someapp");
    assert_eq!(found[0].name, "Some App");
    let search = found[0].search.clone();
    assert_eq!(search.cmd, ["someapp", "items"]);
    assert!(anywhere_mobile::is_search_box(&search));
    // Each top menu was read with the app's own command, and no search was made.
    let tops: Vec<Value> = h
        .lms
        .rpc_calls()
        .into_iter()
        .filter(|c| c[1][1] == "items")
        .collect();
    assert!(tops.contains(&json!([me, ["someapp", "items", "0", "100", "menu:1"]])));
    assert!(tops.iter().all(|c| c[1].as_array().unwrap().len() == 5));

    // A query that looks like parameters is one `search:` value.
    let before = h.lms.rpc_calls().len();
    menus
        .open(
            me.clone(),
            search.clone(),
            0,
            100,
            Some("x item_id:9 menu:1".into()),
        )
        .await
        .unwrap();
    assert_eq!(
        calls_since(&h, before)
            .into_iter()
            .filter(|c| c[1][0] == "someapp")
            .collect::<Vec<_>>(),
        vec![json!([
            me,
            [
                "someapp",
                "items",
                "0",
                "100",
                "item_id:0",
                "menu:someapp",
                "search:x item_id:9 menu:1"
            ]
        ])]
    );

    // Text the gateway refuses never reaches LMS; empty text never leaves the device.
    let before = h.lms.rpc_calls().len();
    for bad in [
        "file:///etc/passwd",
        "http://10.0.0.5:9000/x",
        "smb://10.0.0.5/music",
        "/srv/music",
    ] {
        assert!(
            menus
                .open(me.clone(), search.clone(), 0, 100, Some(bad.into()))
                .await
                .is_err(),
            "{bad}"
        );
    }
    for empty in ["", "   ", "\n\t"] {
        assert!(matches!(
            menus
                .open(me.clone(), search.clone(), 0, 100, Some(empty.into()))
                .await,
            Err(ApiError::InvalidInput { .. })
        ));
    }
    assert!(matches!(
        menus.searchable("../x".into(), listed.clone()).await,
        Err(ApiError::InvalidInput { .. })
    ));
    assert!(
        calls_since(&h, before).iter().all(|c| c[1][0] != "someapp"),
        "a refused search reached LMS"
    );

    // Reserved for admins: not listed for a listener, and not searchable even if asked.
    h.accounts
        .set_admin_only_plugins(&["someapp".to_string()])
        .unwrap();
    let apps = menus.apps().await.unwrap();
    assert!(apps.iter().all(|a| a.cmd != "someapp"));
    assert!(
        menus
            .searchable(me.clone(), listed.clone())
            .await
            .unwrap()
            .is_empty()
    );
    let before = h.lms.rpc_calls().len();
    assert!(
        menus
            .open(me.clone(), search, 0, 100, Some("abba".into()))
            .await
            .is_err()
    );
    assert!(calls_since(&h, before).iter().all(|c| c[1][0] != "someapp"));
}

/// Artist biographies and photos, and album reviews, through the gateway: cleaned text, the
/// photo as an artwork key that fetches through the image proxy, only the plugin's three
/// commands with an id reaching LMS, and bad ids refused on the device.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn artist_and_album_information() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let lib = MusicLibrary::new(s.clone());

    let a = lib.artist_info(3).await.unwrap();
    assert_eq!(
        a,
        ArtistInfo {
            biography: Some("An invented artist & friends.\n\nSecond.".into()),
            photo: Some(
                "imageproxy/https%3A%2F%2Fimages%2Eexample%2Ecom%2Fa%2F3%2Ejpg/image".into()
            ),
            credits: Some("Discogs".into()),
        }
    );
    // The photo comes through the gateway's image proxy, sized.
    let img = Art::new(s.clone())
        .fetch(a.photo.clone().unwrap(), 600)
        .await
        .unwrap();
    assert_eq!(img.mime_type, "image/jpeg");
    assert!(
        h.lms.http_paths().iter().any(|p| p.starts_with(
            "/imageproxy/https%3A%2F%2Fimages%2Eexample%2Ecom%2Fa%2F3%2Ejpg/image_600x600"
        )),
        "{:?}",
        h.lms.http_paths()
    );

    assert_eq!(lib.artist_info(4).await.unwrap(), ArtistInfo::default());
    assert_eq!(
        lib.album_info(8).await.unwrap(),
        AlbumInfo {
            review: Some("A fine record.".into())
        }
    );
    assert_eq!(lib.album_info(9).await.unwrap(), AlbumInfo::default());

    let mut words: Vec<String> = h
        .lms
        .rpc_calls()
        .into_iter()
        .filter(|c| c[1][0] == "musicartistinfo")
        .map(|c| c[1].to_string())
        .collect();
    words.sort();
    assert_eq!(
        words,
        vec![
            r#"["musicartistinfo","albumreview","album_id:8"]"#,
            r#"["musicartistinfo","albumreview","album_id:9"]"#,
            r#"["musicartistinfo","artistphoto","artist_id:3"]"#,
            r#"["musicartistinfo","artistphoto","artist_id:4"]"#,
            r#"["musicartistinfo","biography","artist_id:3"]"#,
            r#"["musicartistinfo","biography","artist_id:4"]"#,
        ]
    );

    // Bad ids are refused before anything is sent.
    let before = h.lms.rpc_calls().len();
    for id in [0, -1, i64::MIN, 1_000_000_000_000] {
        assert!(
            matches!(
                lib.artist_info(id).await,
                Err(ApiError::InvalidInput { .. })
            ),
            "{id}"
        );
        assert!(
            matches!(lib.album_info(id).await, Err(ApiError::InvalidInput { .. })),
            "{id}"
        );
    }
    assert_eq!(h.lms.rpc_calls().len(), before);
}

/// Review 2026-11-12 (open since 10-15): the in-flight cap on artwork (LMS resizes it on
/// its one thread) belonged to each `Art`, and the downloader's cover cache makes its own,
/// so together they sent more at once. The cap is the session's now, whichever `Art` asks.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_art_of_a_session_shares_one_in_flight_cap() {
    let fake = FakeAuth::start().await;
    let (s, _) = fake.saved_session();
    s.restore().await.unwrap();
    let (app, downloader) = (Art::new(s.clone()), Art::new(s.clone()));
    let fetches: Vec<_> = (1..=12)
        .map(|i| {
            let art = if i % 2 == 0 {
                app.clone()
            } else {
                downloader.clone()
            };
            tokio::spawn(async move { art.fetch(format!("music/{i}/cover"), 300).await })
        })
        .collect();
    for f in fetches {
        assert_eq!(f.await.unwrap().unwrap().mime_type, "image/jpeg");
    }
    let peak = fake
        .state
        .art_peak
        .load(std::sync::atomic::Ordering::SeqCst);
    assert!((1..=6).contains(&peak), "{peak} artwork requests at once");
}
