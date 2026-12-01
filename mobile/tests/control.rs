//! Browsing, remote control and artwork against the real gateway: every command the app
//! can send must pass the gateway's allow-list, and refusals must surface as `Forbidden`.

mod common;

use anywhere_mobile::{
    AlbumSort, ApiError, Art, MusicLibrary, Placement, PlaybackMode, Players, RepeatMode,
    Selection, ShuffleMode,
};
use common::*;
use serde_json::json;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn library_calls_parse_through_the_gateway() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let lib = MusicLibrary::new(s.clone());

    let page = lib
        .albums(0, 100, AlbumSort::Title, None, Default::default())
        .await
        .unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.items[0].title, "First Album");
    assert_eq!(
        page.items[0].artwork.as_deref(),
        Some("music/abcdef12/cover")
    );
    assert_eq!(page.items[0].artist_id, Some(3));

    let tracks = lib.album_tracks(7).await.unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].duration_secs, Some(61.5));
    assert_eq!(tracks[1].track_number, Some(2));

    assert_eq!(
        lib.artists(0, 50, None, Default::default())
            .await
            .unwrap()
            .items[0]
            .name,
        "Artist"
    );
    assert_eq!(
        lib.genres(0, 50, None, None).await.unwrap().items[0].name,
        "Jazz"
    );
    let found = lib.search("first".into(), 10).await.unwrap();
    assert_eq!(found.albums[0].id, 7);
    assert_eq!(found.tracks[0].id, Some(1));
    assert_eq!(found.artists[0].id, 3);
    assert_eq!(lib.album(7).await.unwrap().unwrap().id, 7);
    assert_eq!(lib.artist_albums(3, None).await.unwrap().len(), 2);
}

/// Classical works (issue #56): every works call passes the real gateway's allow-list and
/// parses what LMS answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn works_recordings_and_their_tracks_parse_through_the_gateway() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let lib = MusicLibrary::new(s.clone());

    assert!(lib.works_available(None).await.unwrap());
    let page = lib.works(0, 100, None, Default::default()).await.unwrap();
    assert_eq!(page.total, 2);
    let goldberg = &page.items[0];
    assert_eq!(
        (goldberg.id, goldberg.title.as_str()),
        (1, "Goldberg Variations")
    );
    assert_eq!(goldberg.composer.as_deref(), Some("B Composer"));
    assert_eq!(goldberg.composer_id, Some(4));
    assert_eq!(goldberg.album_count, 2);
    assert_eq!(goldberg.artwork.as_deref(), Some("music/abcdef12/cover"));
    // Ids arrive as numbers or as strings.
    assert_eq!((page.items[1].id, page.items[1].composer_id), (2, Some(7)));

    assert_eq!(
        lib.works(0, 100, Some("gold".into()), Default::default())
            .await
            .unwrap()
            .items
            .len(),
        2
    );
    assert_eq!(lib.composer_works(4, None).await.unwrap().len(), 2);
    assert_eq!(lib.work(2).await.unwrap().unwrap().title, "Symphony No. 5");
    assert!(lib.work(99).await.unwrap().is_none());

    let recordings = lib.work_recordings(1, None).await.unwrap();
    assert_eq!(recordings.len(), 3);
    assert_eq!(
        (recordings[0].album_id, recordings[0].performance.as_deref()),
        (4, None)
    );
    assert!(recordings[0].performers.is_empty());
    assert_eq!(
        (recordings[1].album_id, recordings[1].performance.as_deref()),
        (1, Some("1955"))
    );
    assert_eq!(recordings[1].performers.len(), 2);
    assert_eq!(recordings[1].performers[1].artist_id, Some(6));
    assert_eq!(recordings[2].performance.as_deref(), Some("1981"));

    // A recording's tracks: picked out of the album's by work and performance, on the device.
    let ids = |t: Vec<anywhere_mobile::Track>| t.into_iter().map(|t| t.id).collect::<Vec<_>>();
    assert_eq!(
        ids(lib
            .recording_tracks(1, 1, Some("1955".into()))
            .await
            .unwrap()),
        [Some(31), Some(32)]
    );
    let later = lib
        .recording_tracks(1, 1, Some("1981".into()))
        .await
        .unwrap();
    assert_eq!(later[0].work.as_deref(), Some("Goldberg Variations"));
    assert_eq!(later[0].composer.as_deref(), Some("B Composer"));
    assert_eq!(ids(later), [Some(33), Some(34)]);
    assert!(lib.recording_tracks(1, 1, None).await.unwrap().is_empty());
    // The whole album falls into its two performances, then the encore on its own.
    let groups = anywhere_mobile::work_groups(lib.album_tracks(1).await.unwrap());
    assert_eq!(groups.len(), 3);
    assert_eq!(
        (
            groups[1].start,
            groups[1].count,
            groups[1].performance.as_deref()
        ),
        (2, 2, Some("1981"))
    );
    assert_eq!((groups[2].work.as_deref(), groups[2].count), (None, 1));
    // An album with no works has no groups.
    assert!(anywhere_mobile::work_groups(lib.album_tracks(7).await.unwrap()).is_empty());

    // Playing a recording: its tracks as one list, now, next and at the end, each through
    // the gateway's allow-list.
    let players = Players::new(s.clone());
    let me = s.current().unwrap().device.player_id;
    for placement in [
        Placement::PlayNow,
        Placement::PlayNext,
        Placement::AddToQueue,
    ] {
        players
            .enqueue_tracks(me.clone(), vec![31, 32], placement)
            .await
            .unwrap();
    }
    assert!(matches!(
        players
            .enqueue_tracks(me.clone(), vec![31, -1], Placement::PlayNext)
            .await,
        Err(ApiError::InvalidInput { .. })
    ));

    // Ids that are not ids never leave the device (LMS takes -1 as "every work").
    for bad in [0, -1] {
        assert!(matches!(
            lib.work(bad).await,
            Err(ApiError::InvalidInput { .. })
        ));
        assert!(matches!(
            lib.work_recordings(bad, None).await,
            Err(ApiError::InvalidInput { .. })
        ));
        assert!(matches!(
            lib.recording_tracks(1, bad, None).await,
            Err(ApiError::InvalidInput { .. })
        ));
        assert!(matches!(
            lib.recording_tracks(bad, 1, None).await,
            Err(ApiError::InvalidInput { .. })
        ));
    }
    assert!(matches!(
        lib.works_available(Some("../x".into())).await,
        Err(ApiError::InvalidInput { .. })
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_command_the_app_sends_passes_the_allow_list() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let me = s.current().unwrap().device.player_id;
    let lib = MusicLibrary::new(s.clone());
    let players = Players::new(s.clone());

    for sort in [
        AlbumSort::Title,
        AlbumSort::Artist,
        AlbumSort::Year,
        AlbumSort::Newest,
        AlbumSort::Random,
    ] {
        lib.albums(
            500,
            500,
            sort,
            Some("AC/DC Live 1990/91".into()),
            Default::default(),
        )
        .await
        .unwrap();
    }
    lib.album(7).await.unwrap();
    lib.album_tracks(7).await.unwrap();
    lib.artists(0, 500, Some("beatles".into()), Default::default())
        .await
        .unwrap();
    lib.artist_albums(12, None).await.unwrap();
    lib.genres(0, 100, None, None).await.unwrap();
    lib.search("abba gold".into(), 20).await.unwrap();
    players.list().await.unwrap();

    let p = || me.clone();
    let status = players.status(p()).await.unwrap();
    assert_eq!(status.mode, PlaybackMode::Playing);
    assert_eq!(status.volume, 40);
    players.queue(p(), 0, 100).await.unwrap();
    players.play(p()).await.unwrap();
    players.set_paused(p(), true).await.unwrap();
    players.set_paused(p(), false).await.unwrap();
    players.toggle_pause(p()).await.unwrap();
    players.stop(p()).await.unwrap();
    players.next(p()).await.unwrap();
    players.previous(p()).await.unwrap();
    players.jump_to(p(), 3).await.unwrap();
    players.seek(p(), 83.25).await.unwrap();
    players.set_volume(p(), 55).await.unwrap();
    players.toggle_mute(p()).await.unwrap();
    for m in [ShuffleMode::Off, ShuffleMode::Songs, ShuffleMode::Albums] {
        players.set_shuffle(p(), m).await.unwrap();
    }
    for m in [RepeatMode::Off, RepeatMode::One, RepeatMode::All] {
        players.set_repeat(p(), m).await.unwrap();
    }
    players.set_power(p(), true).await.unwrap();
    for sel in [
        Selection::Album { id: 7 },
        Selection::Track { id: 1 },
        Selection::Artist { id: 3 },
    ] {
        for placement in [
            Placement::PlayNow,
            Placement::PlayNext,
            Placement::AddToQueue,
        ] {
            players.enqueue(p(), sel, placement, Some(1)).await.unwrap();
        }
    }

    // LMS saw exactly what the app built (the gateway passes every argument as text), for
    // the app's own player.
    let calls = h.lms.rpc_calls();
    for want in [
        json!([
            me,
            ["playlistcontrol", "cmd:load", "album_id:7", "play_index:1"]
        ]),
        json!([me, ["time", "83.3"]]),
        json!([me, ["mixer", "volume", "55"]]),
        json!([
            "",
            [
                "albums",
                "500",
                "500",
                "tags:aljySw",
                "sort:new",
                "search:AC/DC Live 1990/91"
            ]
        ]),
    ] {
        assert!(calls.contains(&want), "{want} not sent");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refusals_surface_as_forbidden() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let players = Players::new(s.clone());
    let before = h.lms.rpc_calls().len();

    // Commands outside the allow-list.
    for cmd in [
        json!(["pref", "audiodir", "?"]),
        json!(["readdirectory", 0, 10, "folder:/"]),
        json!(["playlist", "play", "file:///srv/music/x.flac"]),
        json!(["rescan"]),
        json!(["albums", 0, 100000]),
    ] {
        let raw = cmd.as_array().unwrap().clone();
        assert!(
            matches!(s.rpc_raw("", raw).await, Err(ApiError::Forbidden { .. })),
            "{cmd} was not refused"
        );
    }
    // A player this listener may not control.
    assert!(matches!(
        players.play(HOME_PLAYER.into()).await,
        Err(ApiError::Forbidden { .. })
    ));
    // Someone else's phone.
    let (bob, _) = {
        let store = MemStore::new();
        let b = h.session(store.clone());
        b.login("bob".into(), PW.into(), None).await.unwrap();
        (b, store)
    };
    let bobs_player = bob.current().unwrap().device.player_id;
    assert!(matches!(
        players.set_volume(bobs_player, 100).await,
        Err(ApiError::Forbidden { .. })
    ));
    // Nothing refused reached LMS (the gateway may refresh its list of apps meanwhile).
    for call in &h.lms.rpc_calls()[before..] {
        let cmd = call[1][0].as_str().unwrap_or("");
        assert!(
            matches!(cmd, "apps" | "radios" | "menu"),
            "{call} reached LMS"
        );
    }

    // Malformed ids never leave the device.
    for bad in ["", "../../x", "aa:bb:cc:dd:ee", "AA-BB-CC-DD-EE-01"] {
        assert!(matches!(
            players.play(bad.into()).await,
            Err(ApiError::InvalidInput { .. })
        ));
    }
    assert!(matches!(
        MusicLibrary::new(s.clone()).album_tracks(-1).await,
        Err(ApiError::InvalidInput { .. })
    ));
    assert!(matches!(
        players
            .enqueue(
                s.current().unwrap().device.player_id,
                Selection::Album { id: 0 },
                Placement::PlayNow,
                None
            )
            .await,
        Err(ApiError::InvalidInput { .. })
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_players_list_shows_only_permitted_players() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    // The fake LMS lists a home player alice isn't granted: filtered out by the gateway.
    assert!(Players::new(s.clone()).list().await.unwrap().is_empty());
    h.accounts.grant_player("alice", HOME_PLAYER).unwrap();
    let list = Players::new(s.clone()).list().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "Home One");
    Players::new(s.clone())
        .play(HOME_PLAYER.into())
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn artwork_is_fetched_with_the_token_and_capped() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let art = Art::new(s.clone());

    let img = art.fetch("music/abcdef12/cover".into(), 300).await.unwrap();
    assert_eq!(img.bytes, b"IMAGEDATA");
    assert_eq!(img.mime_type, "image/jpeg");
    assert!(
        h.lms
            .http_paths()
            .contains(&"/music/abcdef12/cover_300x300".to_string())
    );
    art.fetch("html/images/radio.png".into(), 300)
        .await
        .unwrap();

    // Over the cap: refused, never truncated.
    let small = Art::with_limit(s.clone(), 1024 * 1024);
    match small.fetch("music/99999999/cover".into(), 300).await {
        Err(ApiError::Server { detail, .. }) => assert!(detail.contains("too large"), "{detail}"),
        other => panic!("expected a size refusal, got {other:?}"),
    }
    // The default cap allows a normal large cover.
    assert_eq!(
        art.fetch("music/99999999/cover".into(), 300)
            .await
            .unwrap()
            .bytes
            .len(),
        HUGE_COVER
    );
    // Not an image (the gateway refuses it too).
    assert!(art.fetch("music/66666666/cover".into(), 300).await.is_err());

    // Hostile keys never reach the network.
    let before = h.lms.http_paths().len();
    for key in [
        "../v1/rpc",
        "music/1/cover/../../../v1/me",
        "music/%2e%2e/cover",
        "music/current/cover",
        "imageproxy/file%3A%2F%2F%2Fetc%2Fpasswd/image",
        "html/images/../../x.png",
    ] {
        assert!(
            matches!(
                art.fetch(key.into(), 300).await,
                Err(ApiError::InvalidInput { .. })
            ),
            "{key}"
        );
    }
    assert_eq!(h.lms.http_paths().len(), before);

    // An expired token is renewed for artwork too.
    s.debug_invalidate_access_token();
    art.fetch("music/abcdef12/cover".into(), 100).await.unwrap();
}

/// The Rooms view (Wave 2 §4.3): several statuses at once, each player's failure in its
/// own entry, every id checked before anything is sent, at most 20 players; and the
/// per-room controls (volume, power, sync, unsync) pass the allow-list for permitted
/// players and are refused for others.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rooms_read_every_permitted_player_and_refuse_bad_input() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let me = s.current().unwrap().device.player_id;
    h.accounts.grant_player("alice", HOME_PLAYER).unwrap();
    let players = Players::new(s.clone());
    let (bob, _) = {
        let store = MemStore::new();
        let b = h.session(store.clone());
        b.login("bob".into(), PW.into(), None).await.unwrap();
        (b, store)
    };
    let bobs = bob.current().unwrap().device.player_id;

    let rooms = players
        .statuses(vec![
            me.clone(),
            HOME_PLAYER.into(),
            bobs.clone(),
            me.clone(),
        ])
        .await
        .unwrap();
    assert_eq!(rooms.len(), 3, "a repeat is read once");
    assert_eq!(rooms[0].player_id, me);
    assert!(rooms[0].status.is_some() && rooms[0].error.is_none());
    assert_eq!(rooms[1].player_id, HOME_PLAYER);
    assert!(rooms[1].status.is_some());
    // Someone else's phone: refused by the gateway, reported in its own entry.
    assert_eq!(rooms[2].player_id, bobs);
    assert!(rooms[2].status.is_none() && rooms[2].error.is_some());

    // Bad input never leaves the device.
    let before = h.lms.rpc_calls().len();
    for bad in [
        vec![me.clone(), "../../x".to_string()],
        vec!["".to_string()],
        (0..21).map(|n| format!("02:00:00:00:01:{n:02x}")).collect(),
    ] {
        assert!(matches!(
            players.statuses(bad).await,
            Err(ApiError::InvalidInput { .. })
        ));
    }
    assert!(players.statuses(vec![]).await.unwrap().is_empty());
    assert_eq!(h.lms.rpc_calls().len(), before, "nothing sent");

    // A room's controls: volume, power, joining a group and leaving it.
    players.set_volume(HOME_PLAYER.into(), 40).await.unwrap();
    players.set_power(HOME_PLAYER.into(), false).await.unwrap();
    players
        .set_synced(HOME_PLAYER.into(), me.clone(), true)
        .await
        .unwrap();
    players
        .set_synced(HOME_PLAYER.into(), me.clone(), false)
        .await
        .unwrap();
    players.sync_groups().await.unwrap();
    let calls = h.lms.rpc_calls();
    for want in [
        json!([HOME_PLAYER, ["mixer", "volume", "40"]]),
        json!([HOME_PLAYER, ["power", "0"]]),
        json!([HOME_PLAYER, ["sync", me]]),
        json!([me, ["sync", "-"]]),
    ] {
        assert!(calls.contains(&want), "{want} not sent");
    }
    // Joining someone else's player, or a player to itself: refused.
    assert!(matches!(
        players
            .set_synced(HOME_PLAYER.into(), bobs.clone(), true)
            .await,
        Err(ApiError::Forbidden { .. })
    ));
    assert!(matches!(
        players.set_synced(me.clone(), me.clone(), true).await,
        Err(ApiError::InvalidInput { .. })
    ));
    assert!(matches!(
        players.set_volume(bobs, 10).await,
        Err(ApiError::Forbidden { .. })
    ));
}

/// Regression (issue #37): a stream's artwork comes from LMS as
/// `/imageproxy/<escaped URL>/image.<ext>` with no size, which LMS answers with a redirect to
/// the external URL (as the fake does) that the gateway never follows. The app must ask for
/// it at a size, and get the image.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_streams_artwork_is_fetched_at_a_size() {
    let h = Harness::start().await;
    let (s, _) = h.alice().await;
    let me = s.current().unwrap().device.player_id;
    *h.lms.status.lock().unwrap() = Some(json!({
        "player_name": "Phone", "mode": "play", "time": 30.5, "remote": 1,
        "current_title": "Radio Two", "mixer volume": 40, "playlist_tracks": 1,
        "playlist_cur_index": "0",
        "playlist_loop": [{
            "id": -123, "remote": 1, "coverid": -123, "title": "Song", "artist": "Artist",
            "artwork_url": "/imageproxy/https%3A%2F%2Fimages.example.com%2Fimages%2Fic%2F320x320%2Fp0abcd.jpg/image.jpg",
            "playlist index": 0
        }]
    }));
    let status = Players::new(s.clone()).status(me).await.unwrap();
    let key = status
        .current
        .unwrap()
        .artwork
        .expect("the stream's artwork");
    let img = Art::new(s.clone()).fetch(key, 300).await.unwrap();
    assert_eq!(img.mime_type, "image/jpeg");
    assert_eq!(img.bytes, b"IMAGEDATA");
    let paths = h.lms.http_paths();
    assert!(
        paths.iter().any(|p| p
            == "/imageproxy/https%3A%2F%2Fimages%2Eexample%2Ecom%2Fimages%2Fic%2F320x320%2Fp0abcd%2Ejpg/image_300x300"),
        "{paths:?}"
    );
    assert!(
        !paths.iter().any(|p| p.ends_with("/image.jpg")),
        "{paths:?}"
    );
}
