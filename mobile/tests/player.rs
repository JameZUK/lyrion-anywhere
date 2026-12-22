//! This phone as an LMS player, end to end: the real gateway (in-process) in front of a
//! fake LMS that speaks Slimproto and serves `/stream.mp3`, and the engine with a pull
//! output standing in for the audio device.
//!
//! Covered: gapless, bit-perfect playback of FLAC to the end of the playlist with the
//! right STAT events; a source-rate change reopening the output; resuming after the
//! connection drops mid-stream (LMS never sees the player leave, and no audio is lost or
//! repeated); token expiry; refusals (unsupported formats, streams the gateway's policy
//! refuses, server redirects); hostile frames from LMS; stopping and signing out.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anywhere_core::proto::{Strm, encode_server_frame, format_mac};
use anywhere_mobile::{
    DspSettings, LocalPlayback, LocalPlayer, LocalPlayerConfig, LocalPlayerObserver,
    LocalPlayerStatus, MixerOffer, NotBitPerfect, OfferBlocker, OutputClock, OutputKind,
    OutputNegotiator, OutputOffers, PcmEncoding, PlayerConnection, Server, Session, SignalPathInfo,
    SignalVerdict,
};
use common::flac;
use common::*;
use tokio::io::AsyncWriteExt;
use tokio::net::tcp::OwnedWriteHalf;

#[derive(Default)]
struct Obs {
    statuses: Mutex<Vec<LocalPlayerStatus>>,
    paths: Mutex<Vec<Option<SignalPathInfo>>>,
}

impl LocalPlayerObserver for Obs {
    fn on_status(&self, status: LocalPlayerStatus) {
        self.statuses.lock().unwrap().push(status);
    }
    fn on_signal_path(&self, path: Option<SignalPathInfo>) {
        self.paths.lock().unwrap().push(path);
    }
}

impl Obs {
    fn saw(&self, f: impl Fn(&LocalPlayerStatus) -> bool) -> bool {
        self.statuses.lock().unwrap().iter().any(f)
    }
    fn last_path(&self) -> Option<SignalPathInfo> {
        self.paths
            .lock()
            .unwrap()
            .iter()
            .rev()
            .flatten()
            .next()
            .cloned()
    }
}

/// Audio pulled from the player, as (sample rate, samples) runs: float, or integers in
/// the output's format (as a DAC receives them) when pulling integers.
#[derive(Default)]
struct Pulled {
    runs: Mutex<Vec<(u32, Vec<f32>)>>,
    int_runs: Mutex<Vec<(u32, PcmEncoding, Vec<i32>)>>,
}

impl Pulled {
    fn frames(&self) -> usize {
        let f: usize = self
            .runs
            .lock()
            .unwrap()
            .iter()
            .map(|(_, s)| s.len() / 2)
            .sum();
        let i: usize = self
            .int_runs
            .lock()
            .unwrap()
            .iter()
            .map(|(_, _, s)| s.len() / 2)
            .sum();
        f + i
    }
    fn all(&self) -> Vec<f32> {
        self.runs
            .lock()
            .unwrap()
            .iter()
            .flat_map(|(_, s)| s.clone())
            .collect()
    }
}

struct Rig {
    h: Harness,
    proxy: Option<Proxy>,
    session: Arc<Session>,
    player: Arc<LocalPlayer>,
    obs: Arc<Obs>,
    lms: OwnedWriteHalf,
    mac: [u8; 6],
    pulled: Arc<Pulled>,
    stop_pull: Arc<AtomicBool>,
    /// While set, nothing is pulled (the output is held up).
    pause_pull: Arc<AtomicBool>,
    /// The cache folder, if the player spools.
    cache: Option<std::path::PathBuf>,
    /// The downloads folder the player reads, if any.
    downloads: Option<std::path::PathBuf>,
    /// The HTTP-aware proxy that plays tricks on stream requests, if any.
    streams: Option<StreamProxy>,
}

/// How a rig is set up (see [`rig_opts`]).
#[derive(Default)]
struct RigOpts {
    proxy: bool,
    /// The proxy hides the gateway's `resume_grace` feature (an older gateway).
    old_gateway: bool,
    negotiator: Option<Arc<dyn OutputNegotiator>>,
    dsp: DspSettings,
    /// Spool streams to a fresh cache folder (read-ahead on).
    spool: bool,
    /// The gateway's `max_resume_grace`.
    max_grace_s: Option<u64>,
    /// Pull at this many times real time (`None`: as fast as the engine fills).
    pace: Option<f64>,
    /// Read-ahead reports a track ready after this much is heard.
    ready_after_ms: Option<u64>,
    /// Start with pulling paused.
    paused: bool,
    /// The replay cache's size (needs `spool`).
    cache_bytes: u64,
    /// A proxy that counts what the gateway sends (what the phone downloads).
    counting: bool,
    /// Before the player starts: whether alice may download.
    downloads: Option<bool>,
    /// Give the player a downloads folder (Phase C).
    downloads_dir: bool,
    /// With `counting`: the gateway never sees `?limit=` (it sends more than asked).
    ignore_limit: bool,
    /// A proxy that records what the player sends on each connection.
    record: bool,
    /// An HTTP-aware proxy in front, for tricks on stream requests ([`StreamProxy`]).
    stream_proxy: bool,
}

async fn rig(with_proxy: bool) -> Rig {
    rig_with(with_proxy, None, DspSettings::default()).await
}

/// A rig whose player negotiates its output with `negotiator` (a stand-in for Android's
/// `AudioManager`) and is pulled as integers when one is given.
async fn rig_with(
    with_proxy: bool,
    negotiator: Option<Arc<dyn OutputNegotiator>>,
    dsp: DspSettings,
) -> Rig {
    rig_opts(RigOpts {
        proxy: with_proxy,
        negotiator,
        dsp,
        ..RigOpts::default()
    })
    .await
}

/// A fresh, empty cache folder for spools.
fn temp_cache() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!(
        "anywhere-player-cache-{}-{}",
        std::process::id(),
        anywhere_gateway::random_id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Every spool file under `root` (any depth).
fn spool_files(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "spool") {
                out.push(p);
            }
        }
    }
    out
}

async fn rig_opts(o: RigOpts) -> Rig {
    let pull_ints = o.negotiator.is_some();
    let h = match o.max_grace_s {
        Some(s) => Harness::start_with(|c| c.max_resume_grace = Duration::from_secs(s)).await,
        None => Harness::start().await,
    };
    if let Some(on) = o.downloads {
        h.accounts.set_downloads("alice", on, None).unwrap();
    }
    let proxy = if o.record {
        Some(Proxy::start_recording(h.addr).await)
    } else if o.counting && o.ignore_limit {
        Some(Proxy::start_ignoring_limit(h.addr).await)
    } else if o.counting {
        Some(Proxy::start_counting(h.addr).await)
    } else if o.proxy || o.old_gateway {
        let rewrite = o.old_gateway.then(|| {
            (
                b"\"resume_grace\":true".to_vec(),
                b"\"resume_grace\":null".to_vec(),
            )
        });
        Some(Proxy::start_rewriting(h.addr, rewrite).await)
    } else {
        None
    };
    let streams = if o.stream_proxy {
        Some(StreamProxy::start(h.addr).await)
    } else {
        None
    };
    let server: Arc<Server> = match (&proxy, &streams) {
        (Some(p), _) => p.server(),
        (None, Some(s)) => s.server(),
        (None, None) => h.server(),
    };
    let session = Session::new(server, MemStore::new(), "Test phone".into()).unwrap();
    session
        .login("alice".into(), PW.into(), None)
        .await
        .unwrap();
    let cache = o.spool.then(temp_cache);
    let downloads = o.downloads_dir.then(temp_cache);
    let player = LocalPlayer::new(
        session.clone(),
        LocalPlayerConfig {
            output: OutputKind::Pull,
            max_sample_rate: 192_000,
            cache_dir: cache.as_ref().map(|c| c.to_string_lossy().into_owned()),
            read_ahead: true,
            stream_cache_bytes: o.cache_bytes,
            downloads_dir: downloads.as_ref().map(|d| d.to_string_lossy().into_owned()),
            dsp: o.dsp,
        },
    );
    player.set_output_negotiator(o.negotiator);
    if let Some(ms) = o.ready_after_ms {
        player.debug_set_ready_after_ms(ms);
    }
    let obs = Arc::new(Obs::default());
    player.start(obs.clone()).unwrap();
    let lms = h.lms.slim_conn().await;
    wait_for("HELO", || {
        h.lms.slim_events().first().map(String::as_str) == Some("HELO")
    })
    .await;
    let helo = &h.lms.slim_payloads(b"HELO")[0];
    let mac: [u8; 6] = helo[2..8].try_into().unwrap();

    // Pull like an audio device: a little faster than real time, or paced.
    let pulled = Arc::new(Pulled::default());
    let stop_pull = Arc::new(AtomicBool::new(false));
    let pause_pull = Arc::new(AtomicBool::new(o.paused));
    let (p, out, stop, pause) = (
        player.clone(),
        pulled.clone(),
        stop_pull.clone(),
        pause_pull.clone(),
    );
    let pace = o.pace;
    tokio::spawn(async move {
        // Paced: the device frames consumed so far, and since when.
        let mut started: Option<(std::time::Instant, u32)> = None;
        let mut consumed = 0u64;
        while !stop.load(Ordering::SeqCst) {
            if pause.load(Ordering::SeqCst) {
                started = None;
                tokio::time::sleep(Duration::from_millis(4)).await;
                continue;
            }
            let mut want = 2048u32;
            if let Some(speed) = pace {
                let rate = p.status().output_rate;
                match started {
                    Some((t, r)) if r == rate && rate > 0 => {
                        let due = (t.elapsed().as_secs_f64() * f64::from(rate) * speed) as u64;
                        want = due.saturating_sub(consumed).min(2048) as u32;
                    }
                    _ => {
                        started = Some((std::time::Instant::now(), rate));
                        consumed = 0;
                        want = 0;
                    }
                }
                if want == 0 {
                    tokio::time::sleep(Duration::from_millis(4)).await;
                    continue;
                }
            }
            if pull_ints {
                let b = p.read_pcm_int(want);
                let n = b.audio_samples as usize;
                if n > 0 {
                    let mut runs = out.int_runs.lock().unwrap();
                    match runs.last_mut() {
                        Some((r, e, s)) if *r == b.sample_rate && *e == b.encoding => {
                            s.extend_from_slice(&b.samples[..n])
                        }
                        _ => runs.push((b.sample_rate, b.encoding, b.samples[..n].to_vec())),
                    }
                }
                tokio::time::sleep(Duration::from_millis(4)).await;
                continue;
            }
            let b = p.read_pcm(want);
            if b.sample_rate > 0 {
                consumed += b.samples.len() as u64 / 2;
            } else {
                started = None; // no output (it rests): a new one starts its own clock
            }
            let n = b.audio_samples as usize;
            if n > 0 {
                let mut runs = out.runs.lock().unwrap();
                match runs.last_mut() {
                    Some((r, s)) if *r == b.sample_rate => s.extend_from_slice(&b.samples[..n]),
                    _ => runs.push((b.sample_rate, b.samples[..n].to_vec())),
                }
            }
            tokio::time::sleep(Duration::from_millis(4)).await;
        }
    });
    Rig {
        h,
        proxy,
        session,
        player,
        obs,
        lms,
        mac,
        pulled,
        stop_pull,
        pause_pull,
        cache,
        downloads,
        streams,
    }
}

impl Rig {
    async fn send(&mut self, frame: Vec<u8>) {
        self.lms.write_all(&frame).await.unwrap();
    }

    fn count(&self, event: &str) -> usize {
        self.h
            .lms
            .slim_events()
            .iter()
            .filter(|e| *e == event)
            .count()
    }

    async fn wait_event(&self, event: &str, n: usize, secs: u64) {
        for _ in 0..secs * 100 {
            if self.count(event) >= n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!(
            "{event} ×{n} never arrived; LMS saw {:?}",
            self.h.lms.slim_events()
        );
    }

    fn stop_pulling(&self) {
        self.stop_pull.store(true, Ordering::SeqCst);
    }
}

fn strm_frame(command: u8, format: u8, request: &str) -> Vec<u8> {
    let s = Strm {
        command,
        autostart: b'1',
        format,
        pcm_sample_size: b'?',
        pcm_sample_rate: b'?',
        pcm_channels: b'?',
        pcm_endianness: b'?',
        threshold: 1,
        spdif_enable: 0,
        transition_period: 0,
        transition_type: b'0',
        flags: 0,
        output_threshold: 0,
        slaves: 0,
        replay_gain: 0,
        server_port: 9000,
        server_ip: 0,
        request: request.as_bytes().to_vec(),
    };
    encode_server_frame(*b"strm", &s.encode_payload())
}

fn strm_s(format: u8, mac: &[u8; 6]) -> Vec<u8> {
    let req = format!(
        "GET /stream.mp3?player={} HTTP/1.0\r\n\r\n",
        format_mac(mac)
    );
    strm_frame(b's', format, &req)
}

/// Volume 100 %: LMS sends unity gain (0x10000).
fn audg_full() -> Vec<u8> {
    let mut p = vec![0u8; 18];
    p[8] = 1; // adjust
    p[9] = 255;
    p[10..14].copy_from_slice(&0x10000u32.to_be_bytes());
    p[14..18].copy_from_slice(&0x10000u32.to_be_bytes());
    encode_server_frame(*b"audg", &p)
}

fn assert_bits_equal(got: &[f32], want: &[f32], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: length differs");
    if let Some(i) = got
        .iter()
        .zip(want)
        .position(|(a, b)| a.to_bits() != b.to_bits())
    {
        panic!(
            "{what}: first difference at sample {i}: {} vs {}",
            got[i], want[i]
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plays_flac_gaplessly_and_bit_perfectly_to_the_end() {
    let mut r = rig(false).await;
    assert_eq!(
        format_mac(&r.mac),
        r.session.current().unwrap().device.player_id,
        "HELO uses the MAC the gateway assigned"
    );
    let helo = String::from_utf8_lossy(&r.h.lms.slim_payloads(b"HELO")[0][36..]).into_owned();
    assert!(
        helo.contains("flc") && helo.contains("MaxSampleRate=192000"),
        "{helo}"
    );
    assert!(!helo.contains(",pcm"), "raw PCM is not advertised");

    let t1 = flac::encode(44_100, 16, &flac::noise(44_100 + 123, 16, 1));
    let t2 = flac::encode(44_100, 16, &flac::noise(30_011, 16, 2));
    let mut want = flac::decode(&t1).1;
    want.extend(flac::decode(&t2).1);
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(t1));
        s.push_back(StreamPlan::whole(t2));
    }
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &r.mac.clone())).await;
    // As LMS does: once the player has decoded the track, send the next one.
    r.wait_event("STMd", 1, 20).await;
    let mac = r.mac;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();

    let runs = r.pulled.runs.lock().unwrap().clone();
    assert!(runs.iter().all(|(rate, _)| *rate == 44_100));
    assert_bits_equal(&r.pulled.all(), &want, "two tracks, gapless");

    let ev = r.h.lms.slim_events();
    assert_eq!(r.count("STMc"), 2, "{ev:?}");
    assert_eq!(r.count("STMs"), 2, "one track start each: {ev:?}");
    assert_eq!(r.count("STMd"), 2, "{ev:?}");
    assert_eq!(r.count("STMu"), 1, "{ev:?}");
    assert_eq!(r.count("RESP"), 2);
    assert_eq!(r.count("HELO"), 1);
    // The second track started only after the first was decoded, and played out last.
    let pos = |e: &str| ev.iter().position(|x| x == e).unwrap();
    assert!(pos("STMd") < ev.iter().rposition(|x| x == "STMc").unwrap());
    assert_eq!(
        ev.iter().rposition(|x| x.starts_with("STM") && x != "STMt"),
        ev.iter().rposition(|x| x == "STMu")
    );

    let path = r.obs.last_path().expect("a signal path");
    assert_eq!(path.source_codec, "FLAC");
    assert_eq!((path.source_rate, path.source_bits), (44_100, Some(16)));
    assert_eq!(path.verdict, SignalVerdict::BitPerfect);
    assert!(path.engine_bit_perfect && !path.dsp_active && !path.resampled);
    assert!(!path.bit_perfect, "not claimed through the Android mixer");
    assert!(r.obs.saw(|s| s.playback == LocalPlayback::Playing));
    assert!(r.obs.saw(|s| s.connection == PlayerConnection::Connected));
    r.player.stop();
}

/// A player whose output rests like a device's, pulled in real time, with `tracks` to serve.
async fn resting_rig(tracks: &[Vec<u8>]) -> Rig {
    let mut r = rig_opts(RigOpts {
        pace: Some(1.0),
        ..RigOpts::default()
    })
    .await;
    r.player.debug_rest_output();
    for t in tracks {
        let plan = StreamPlan::whole(t.clone());
        r.h.lms.streams.lock().unwrap().push_back(plan);
    }
    r.send(audg_full()).await;
    r
}

/// Regression (#81): paused by LMS, the player kept its output open and played silence, so a
/// Bluetooth headset went on believing music played and its button could not resume. The
/// output is now closed soon after a pause, stays closed, keeps the position, and resuming
/// plays on with the very next frame.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_player_closes_its_output_and_carries_on_where_it_was() {
    let track = flac::encode(44_100, 16, &flac::noise(3 * 44_100, 16, 31));
    let want = flac::decode(&track).1;
    let mut r = resting_rig(&[track]).await;
    let mac = r.mac;
    r.send(strm_s(b'f', &mac)).await;
    for round in 1..=2usize {
        let at = r.pulled.frames() + 22_050;
        let pulled = r.pulled.clone();
        wait_for("audio", move || pulled.frames() >= at).await;
        r.send(strm_frame(b'p', b'f', "")).await;
        r.wait_event("STMp", round, 5).await;
        let p = r.player.clone();
        wait_for("the output closed", move || !p.debug_output_open()).await;
        let (held, elapsed) = (r.pulled.frames(), r.player.status().elapsed_ms);
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert!(!r.player.debug_output_open(), "it stays closed");
        }
        assert_eq!(r.pulled.frames(), held);
        assert_eq!(r.player.status().elapsed_ms, elapsed, "the position holds");
        assert_eq!(r.player.status().playback, LocalPlayback::Paused);
        r.send(strm_frame(b'u', b'f', "")).await;
        r.wait_event("STMr", round, 5).await;
    }
    r.wait_event("STMu", 1, 30).await;
    // The end of the music lets the output go too.
    let p = r.player.clone();
    wait_for("closed at the end", move || !p.debug_output_open()).await;
    r.stop_pulling();
    assert_bits_equal(&r.pulled.all(), &want, "paused twice");
    assert_eq!(r.count("STMo"), 0, "resting is not an underrun");
    r.player.stop();
}

/// Paused on the phone itself (the hold, before LMS's own pause lands): the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_player_held_by_the_phone_closes_its_output() {
    let track = flac::encode(44_100, 16, &flac::noise(2 * 44_100, 16, 32));
    let want = flac::decode(&track).1;
    let mut r = resting_rig(&[track]).await;
    let mac = r.mac;
    r.send(strm_s(b'f', &mac)).await;
    let pulled = r.pulled.clone();
    wait_for("audio", move || pulled.frames() >= 11_025).await;
    r.player.set_hold(true);
    let p = r.player.clone();
    wait_for("the output closed", move || !p.debug_output_open()).await;
    r.player.set_hold(false);
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();
    assert_bits_equal(&r.pulled.all(), &want, "held once");
    r.player.stop();
}

/// Stopped, then another track: the closed output opens for it, and the track is heard from
/// its first frame.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_track_after_a_stop_opens_the_output_again() {
    let first = flac::encode(44_100, 16, &flac::noise(5 * 44_100, 16, 33));
    let second = flac::encode(44_100, 16, &flac::noise(44_100, 16, 34));
    let want = flac::decode(&second).1;
    let mut r = resting_rig(&[first, second]).await;
    let mac = r.mac;
    r.send(strm_s(b'f', &mac)).await;
    let pulled = r.pulled.clone();
    wait_for("audio", move || pulled.frames() >= 11_025).await;
    r.send(strm_frame(b'q', b'f', "")).await;
    let p = r.player.clone();
    wait_for("the output closed", move || !p.debug_output_open()).await;
    r.pulled.runs.lock().unwrap().clear();
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();
    assert_bits_equal(&r.pulled.all(), &want, "the second track, whole");
    r.player.stop();
}

/// A synced group loads a track, then waits for its slowest player: the output is open and
/// silent all the while (its clock runs, for the start to be placed on), and the track then
/// plays from its first frame.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_track_loaded_for_a_synced_start_keeps_the_output_open() {
    let track = flac::encode(44_100, 16, &flac::noise(44_100, 16, 35));
    let want = flac::decode(&track).1;
    let mut r = resting_rig(&[track]).await;
    let mac = r.mac;
    let mut load = strm_s(b'f', &mac);
    // Length (2), "strm" (4), the command, then autostart: '0' waits for `strm u`.
    assert_eq!((load[6], load[7]), (b's', b'1'));
    load[7] = b'0';
    r.send(load).await;
    r.wait_event("STMl", 1, 10).await;
    let p = r.player.clone();
    wait_for("the output open", move || p.debug_output_open()).await;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(r.player.debug_output_open(), "open while it waits");
    }
    assert_eq!(r.pulled.frames(), 0, "and silent");
    r.send(strm_frame(b'u', b'f', "")).await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();
    assert_bits_equal(&r.pulled.all(), &want, "whole");
    r.player.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rate_change_reopens_the_output_at_the_new_rate() {
    let mut r = rig(false).await;
    let t1 = flac::encode(44_100, 16, &flac::noise(22_050, 16, 3));
    let t2 = flac::encode(96_000, 24, &flac::noise(48_000, 24, 4));
    let (want1, want2) = (flac::decode(&t1).1, flac::decode(&t2).1);
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(t1));
        s.push_back(StreamPlan::whole(t2));
    }
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMd", 1, 20).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();

    let runs = r.pulled.runs.lock().unwrap().clone();
    assert_eq!(runs.len(), 2, "one run per rate");
    assert_eq!(runs[0].0, 44_100);
    assert_eq!(runs[1].0, 96_000);
    assert_bits_equal(&runs[0].1, &want1, "44.1 kHz track");
    assert_bits_equal(&runs[1].1, &want2, "96 kHz track");
    let path = r.obs.last_path().unwrap();
    assert_eq!(
        (path.source_rate, path.source_bits, path.output_rate),
        (96_000, Some(24), 96_000)
    );
    assert!(!path.resampled);
    assert!(r.obs.saw(|s| s.output_rate == 96_000));
    // A host that pulls PCM has no device clock: the status says the position is estimated
    // (and, with no buffer reported, no latency is assumed), and counts no errors for it.
    assert!(r.obs.saw(|s| s.output_clock == Some(OutputClock::Estimated)
        && s.output_latency_ms == 0
        && s.output_clock_errors == 0));
    assert!(r.obs.saw(|s| s.output_clock.is_none()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_connection_resumes_mid_stream_without_losing_audio() {
    let mut r = rig(true).await;
    let track = flac::encode(48_000, 24, &flac::noise(48_000 * 4, 24, 5));
    let want = flac::decode(&track).1;
    let gate = Arc::new(tokio::sync::Notify::new());
    r.h.lms.streams.lock().unwrap().push_back(StreamPlan {
        body: track,
        gate_at: Some((400 * 1024, gate.clone())),
    });
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    // Some audio is playing; the stream is held part-way.
    let pulled = r.pulled.clone();
    wait_for("audio", move || pulled.frames() > 10_000).await;
    let reconnects_before = r.obs.statuses.lock().unwrap().len();

    // The phone loses its network.
    r.proxy.as_ref().unwrap().cut_all();
    let obs = r.obs.clone();
    wait_for("reconnecting", move || {
        obs.saw(|s| matches!(s.connection, PlayerConnection::Reconnecting { .. }))
    })
    .await;
    let obs = r.obs.clone();
    wait_for("connected again", move || {
        obs.statuses.lock().unwrap()[reconnects_before..]
            .iter()
            .skip_while(|s| s.connection == PlayerConnection::Connected)
            .any(|s| s.connection == PlayerConnection::Connected)
    })
    .await;
    gate.notify_one();
    r.wait_event("STMu", 1, 40).await;
    r.stop_pulling();

    assert_bits_equal(&r.pulled.all(), &want, "audio across the reconnect");
    assert_eq!(
        r.h.lms.slim_accepted.load(Ordering::SeqCst),
        1,
        "LMS never saw the player leave"
    );
    assert_eq!(r.count("HELO"), 1, "resumed, not a new session");
    assert_eq!(
        r.h.lms.stream_requests(),
        1,
        "the gateway resumed its upstream"
    );
    assert!(r.proxy.as_ref().unwrap().accepted.load(Ordering::SeqCst) >= 4);
}

/// Regression: a connection that died without closing (a network change) was only noticed
/// once the gateway's grace had run out, because the player's own STATs kept resetting the
/// silence limit; it then had to start a new session, which makes LMS restart or stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_that_goes_silent_is_resumed_within_the_grace() {
    let mut r = rig(true).await;
    let track = flac::encode(48_000, 16, &flac::noise(48_000 * 2, 16, 3));
    r.h.lms.streams.lock().unwrap().push_back(StreamPlan {
        body: track,
        gate_at: None,
    });
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    let pulled = r.pulled.clone();
    wait_for("audio", move || pulled.frames() > 10_000).await;
    let before = r.obs.statuses.lock().unwrap().len();
    let accepted = r.proxy.as_ref().unwrap().accepted.load(Ordering::SeqCst);

    r.proxy.as_ref().unwrap().freeze_all();
    let started = std::time::Instant::now();
    loop {
        let reconnected = r.obs.statuses.lock().unwrap()[before..]
            .iter()
            .skip_while(|s| s.connection == PlayerConnection::Connected)
            .any(|s| s.connection == PlayerConnection::Connected);
        if reconnected {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(45),
            "a silent connection must be given up and resumed well within the grace"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(r.proxy.as_ref().unwrap().accepted.load(Ordering::SeqCst) > accepted);
    assert_eq!(r.count("HELO"), 1, "resumed, not a new session");
    assert_eq!(
        r.h.lms.slim_accepted.load(Ordering::SeqCst),
        1,
        "LMS never saw the player leave"
    );
    r.stop_pulling();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expired_token_is_renewed_and_the_session_resumed() {
    let r = rig(true).await;
    r.session.debug_invalidate_access_token();
    r.proxy.as_ref().unwrap().cut_all();
    let obs = r.obs.clone();
    wait_for("reconnecting", move || {
        obs.saw(|s| matches!(s.connection, PlayerConnection::Reconnecting { .. }))
    })
    .await;
    let obs = r.obs.clone();
    wait_for("connected again", move || {
        let st = obs.statuses.lock().unwrap();
        let first_drop = st
            .iter()
            .position(|s| matches!(s.connection, PlayerConnection::Reconnecting { .. }))
            .unwrap();
        st[first_drop..]
            .iter()
            .any(|s| s.connection == PlayerConnection::Connected)
    })
    .await;
    assert_eq!(r.h.lms.slim_accepted.load(Ordering::SeqCst), 1);
    assert_eq!(r.count("HELO"), 1);
    assert!(r.player.is_running());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unsupported_formats_and_refused_streams_fail_cleanly() {
    let mut r = rig(false).await;
    // WMA: refused by the player itself, nothing fetched.
    let mac = r.mac;
    r.send(strm_s(b'w', &mac)).await;
    r.wait_event("STMn", 1, 5).await;
    assert_eq!(r.count("STMc"), 0);

    // A stream for another player: the gateway's policy refuses it (404), so the track
    // fails at once (DSCO) instead of being retried, and LMS is never asked.
    let other = format!(
        "GET /stream.mp3?player={} HTTP/1.0\r\n\r\n",
        format_mac(&[2, 0x4c, 0x41, 9, 9, 9])
    );
    r.send(strm_frame(b's', b'f', &other)).await;
    r.wait_event("DSCO", 1, 10).await;
    let dsco = r.h.lms.slim_payloads(b"DSCO");
    assert_eq!(dsco[0], vec![1], "reported as a failed stream");
    assert_eq!(r.h.lms.stream_requests(), 0);

    // A redirect to another server never reaches the player (and it stays connected).
    let mut serv = vec![10, 0, 0, 10];
    serv.extend_from_slice(b"secret");
    r.send(encode_server_frame(*b"serv", &serv)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(r.player.status().connection, PlayerConnection::Connected);
    assert_eq!(r.h.lms.slim_accepted.load(Ordering::SeqCst), 1);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(r.count("DSCO"), 1, "no retry storm");
}

/// Small deterministic PRNG for the hostile-frame barrage.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hostile_frames_from_lms_never_crash_the_player() {
    let mut r = rig(false).await;
    let mut rng = Rng(0xdead_beef_1234_5678);
    let ops: [&[u8; 4]; 8] = [
        b"strm", b"audg", b"aude", b"setd", b"vers", b"vfdc", b"grfe", b"zzzz",
    ];
    for _ in 0..400 {
        let op = ops[(rng.next() % ops.len() as u64) as usize];
        let len = (rng.next() % 64) as usize;
        let mut payload: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        if op == b"strm" && !payload.is_empty() {
            // Any command but "start" (which would need a stream plan).
            payload[0] = b"pqtfau"[(rng.next() % 6) as usize];
        }
        r.send(encode_server_frame(*op, &payload)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(r.player.is_running(), "the engine survived");

    // And it still plays.
    let track = flac::encode(44_100, 16, &flac::noise(20_000, 16, 6));
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track));
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_frame(b'q', b'f', "")).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 1, 30).await;
    assert!(r.player.is_running());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_says_goodbye_to_lms() {
    let r = rig(false).await;
    r.player.stop();
    wait_for("BYE!", || {
        r.h.lms.slim_events().contains(&"BYE!".to_string())
    })
    .await;
    let obs = r.obs.clone();
    wait_for("stopped", move || {
        obs.saw(|s| matches!(&s.connection, PlayerConnection::Stopped { reason } if reason == "stopped"))
    })
    .await;
    assert!(!r.player.is_running());
    // It can start again: the same player identity comes back.
    let obs = Arc::new(Obs::default());
    r.player.start(obs.clone()).unwrap();
    wait_for("second HELO", || r.count("HELO") == 2).await;
    let helos = r.h.lms.slim_payloads(b"HELO");
    assert_eq!(helos[0][2..8], helos[1][2..8]);
    r.player.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_out_ends_the_player() {
    let r = rig(false).await;
    r.session.logout().await.unwrap();
    let obs = r.obs.clone();
    wait_for("stopped", move || {
        obs.saw(|s| matches!(s.connection, PlayerConnection::Stopped { .. }))
    })
    .await;
    for _ in 0..100 {
        if !r.player.is_running() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!r.player.is_running(), "a refusal is final");
    // And it can't be started while signed out.
    assert!(r.player.start(Arc::new(Obs::default())).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hold_silences_at_once_and_ducking_scales() {
    let mut r = rig(false).await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100 * 3, 16, 8));
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track));
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    let pulled = r.pulled.clone();
    wait_for("audio", move || pulled.frames() > 4_000).await;
    r.player.set_hold(true);
    tokio::time::sleep(Duration::from_millis(60)).await;
    let before = r.pulled.frames();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(r.pulled.frames(), before, "held: nothing more played");
    assert!(r.player.status().held);
    // The app paused LMS meanwhile; LMS stays paused for a while: still silent.
    r.send(strm_frame(b'p', b'f', "")).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(r.pulled.frames(), before);
    // Resumed from LMS (by any controller): the hold releases itself.
    r.send(strm_frame(b'u', b'f', "")).await;
    let pulled = r.pulled.clone();
    wait_for("audio again", move || pulled.frames() > before + 4_000).await;
    r.player.set_duck(true);
    let path = {
        tokio::time::sleep(Duration::from_millis(100)).await;
        r.player.signal_path().unwrap()
    };
    assert!(!path.engine_bit_perfect, "ducking is processing");
    r.stop_pulling();
}

/// The sleep timer's fade (Wave 1): the engine lowers its own output before the timer's
/// end, keeps it down past the end (LMS stops the player then), and cancelling restores
/// full volume at once. Re-arming replaces the fade.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sleep_fade_lowers_the_output_and_cancelling_restores_it() {
    let mut r = rig(false).await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100 * 40, 16, 8));
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track));
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    let pulled = r.pulled.clone();
    wait_for("audio", move || pulled.frames() > 8_000).await;
    let peak_from = |from: usize| -> f32 {
        r.pulled.all()[from.min(r.pulled.all().len())..]
            .iter()
            .fold(0.0f32, |m, s| m.max(s.abs()))
    };
    let full = peak_from(0);
    assert!(full > 0.1, "the noise is loud enough to measure ({full})");

    // A timer far off: nothing changes yet.
    r.player.clone().set_sleep_fade(Some(600.0), 30);
    tokio::time::sleep(Duration::from_millis(150)).await;
    let mark = r.pulled.all().len();
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(
        peak_from(mark) > full * 0.5,
        "full volume well before the fade"
    );

    // Re-armed to end almost now: faded to silence.
    r.player.clone().set_sleep_fade(Some(0.05), 30);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mark = r.pulled.all().len();
    let pulled = r.pulled.clone();
    wait_for("more audio", move || pulled.all().len() > mark + 8_000).await;
    assert!(
        peak_from(mark) < full * 0.01,
        "faded out ({} vs {full})",
        peak_from(mark)
    );
    assert!(
        !r.player.signal_path().unwrap().engine_bit_perfect,
        "a fade is processing"
    );

    // Cancelled (or the timer turned off elsewhere): full volume again at once.
    r.player.clone().set_sleep_fade(None, 30);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mark = r.pulled.all().len();
    let pulled = r.pulled.clone();
    wait_for("audio after cancelling", move || {
        pulled.all().len() > mark + 8_000
    })
    .await;
    assert!(
        peak_from(mark) > full * 0.5,
        "restored ({} vs {full})",
        peak_from(mark)
    );

    // Hostile values: no fade rather than silence, and never a panic.
    for (ends, fade) in [
        (Some(f64::NAN), 30),
        (Some(-5.0), 30),
        (Some(f64::INFINITY), 30),
        (Some(1e12), 30),
        (Some(0.05), 0),
    ] {
        r.player.clone().set_sleep_fade(ends, fade);
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    let mark = r.pulled.all().len();
    let pulled = r.pulled.clone();
    wait_for("audio after junk", move || {
        pulled.all().len() > mark + 8_000
    })
    .await;
    assert!(peak_from(mark) > full * 0.5, "junk leaves the output alone");
    r.stop_pulling();
}

/// A stand-in for Android's `AudioManager` with a USB DAC attached: it offers what a
/// typical DAC lists and records every mixer attribute the engine applies.
struct FakeDac {
    offers: Vec<MixerOffer>,
    accept: bool,
    applied: Mutex<Vec<Option<MixerOffer>>>,
    /// Unplugged: the output is no longer a USB DAC.
    unplugged: AtomicBool,
}

impl FakeDac {
    fn typical(accept: bool) -> Arc<FakeDac> {
        let mut offers = Vec::new();
        for rate in [44_100, 48_000, 96_000, 192_000] {
            for encoding in [PcmEncoding::I16, PcmEncoding::I24Packed, PcmEncoding::I32] {
                offers.push(MixerOffer {
                    encoding,
                    sample_rate: rate,
                    channels: 2,
                    bit_perfect: true,
                });
            }
        }
        Arc::new(FakeDac {
            offers,
            accept,
            applied: Mutex::new(Vec::new()),
            unplugged: AtomicBool::new(false),
        })
    }

    fn applied(&self) -> Vec<Option<MixerOffer>> {
        self.applied.lock().unwrap().clone()
    }
}

impl OutputNegotiator for FakeDac {
    fn offers(&self) -> OutputOffers {
        if self.unplugged.load(Ordering::SeqCst) {
            return OutputOffers {
                device: String::new(),
                blocker: Some(OfferBlocker::NoUsbDac),
                offers: vec![],
            };
        }
        OutputOffers {
            device: "Example USB DAC".into(),
            blocker: None,
            offers: self.offers.clone(),
        }
    }
    fn apply(&self, offer: Option<MixerOffer>) -> bool {
        self.applied.lock().unwrap().push(offer);
        self.accept
    }
}

/// Integers as the decoder delivers them, shifted into a `container`-bit DAC sample.
fn shifted(samples: &[i32], bits: u32, container: u32) -> Vec<i32> {
    samples.iter().map(|s| s << (container - bits)).collect()
}

/// A USB DAC with bit-perfect mixer attributes: each track's mixer attributes are applied
/// (16-bit at 44.1 kHz, then 24-bit at 96 kHz), the output opens in that integer format,
/// the DAC receives the file's very integers, LMS's volume doesn't touch them, the signal
/// path says bit-perfect end to end, and stopping restores Android's mixer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bit_perfect_dac_receives_the_files_integers() {
    let dac = FakeDac::typical(true);
    let mut r = rig_with(false, Some(dac.clone()), DspSettings::default()).await;
    let n1 = flac::noise(22_050, 16, 21);
    let n2 = flac::noise(48_000, 24, 22);
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(flac::encode(44_100, 16, &n1)));
        s.push_back(StreamPlan::whole(flac::encode(96_000, 24, &n2)));
    }
    let mac = r.mac;
    // LMS's volume at 25 %: ignored on a bit-perfect route.
    let mut audg = vec![0u8; 18];
    audg[8] = 1;
    audg[9] = 255;
    audg[10..14].copy_from_slice(&0x4000u32.to_be_bytes());
    audg[14..18].copy_from_slice(&0x4000u32.to_be_bytes());
    r.send(encode_server_frame(*b"audg", &audg)).await;
    r.send(strm_s(b'f', &mac)).await;
    let obs = r.obs.clone();
    wait_for("a bit-perfect path", move || {
        obs.last_path().is_some_and(|p| p.bit_perfect)
    })
    .await;
    let p = r.obs.last_path().unwrap();
    assert!(p.direct && p.fixed_volume && p.not_bit_perfect.is_empty());
    assert_eq!(p.output_device, "Example USB DAC");
    assert_eq!((p.output_bits, p.output_rate), (Some(16), 44_100));
    assert_eq!(p.output_format, "16-bit integer");
    assert!(!p.stages.iter().any(|s| s.name.starts_with("Volume")));
    r.wait_event("STMd", 1, 20).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();

    let runs = r.pulled.int_runs.lock().unwrap().clone();
    assert_eq!(runs.len(), 2, "one run per format");
    assert_eq!((runs[0].0, runs[0].1), (44_100, PcmEncoding::I16));
    assert_eq!((runs[1].0, runs[1].1), (96_000, PcmEncoding::I24Packed));
    assert_eq!(runs[0].2, n1, "16-bit track, integer for integer");
    assert_eq!(runs[1].2, n2, "24-bit track, integer for integer");
    let p = r.obs.last_path().unwrap();
    assert!(p.bit_perfect);
    assert_eq!((p.output_bits, p.output_rate), (Some(24), 96_000));
    // The mixer attributes followed the tracks.
    let applied = dac.applied();
    assert_eq!(applied[0].unwrap().encoding, PcmEncoding::I16);
    assert_eq!(applied.last().unwrap().unwrap().sample_rate, 96_000);
    // Stopping hands the DAC back to Android's mixer.
    r.player.stop();
    let d = dac.clone();
    wait_for("mixer attributes cleared", move || {
        d.applied().last() == Some(&None)
    })
    .await;
}

/// Unplugging the DAC mid-track (the app renegotiates): the output goes back to float
/// through Android's mixer, the mixer attributes are cleared, LMS's volume applies again
/// and the panel says why. Removing the negotiator clears through the one that set them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unplugging_the_dac_renegotiates_mid_track() {
    let dac = FakeDac::typical(true);
    let mut r = rig_with(false, Some(dac.clone()), DspSettings::default()).await;
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(flac::encode(
            48_000,
            24,
            &flac::noise(48_000 * 3, 24, 25),
        )));
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    let obs = r.obs.clone();
    wait_for("bit-perfect", move || {
        obs.last_path().is_some_and(|p| p.bit_perfect)
    })
    .await;
    dac.unplugged.store(true, Ordering::SeqCst);
    r.player.renegotiate_output();
    let obs = r.obs.clone();
    wait_for("back to the mixer", move || {
        obs.last_path().is_some_and(|p| !p.direct)
    })
    .await;
    let p = r.obs.last_path().unwrap();
    assert_eq!(p.not_bit_perfect, vec![NotBitPerfect::NoUsbDac]);
    assert!(!p.fixed_volume && p.engine_bit_perfect);
    assert_eq!(dac.applied().last(), Some(&None), "attributes cleared");
    // Plugged back in: bit-perfect again.
    dac.unplugged.store(false, Ordering::SeqCst);
    r.player.renegotiate_output();
    let obs = r.obs.clone();
    wait_for("bit-perfect again", move || {
        obs.last_path().is_some_and(|p| p.bit_perfect)
    })
    .await;
    // The app drops its negotiator (the service went away): cleared through the old one.
    r.player.set_output_negotiator(None);
    let d = dac.clone();
    wait_for("cleared by the old negotiator", move || {
        d.applied().last() == Some(&None)
    })
    .await;
    let obs = r.obs.clone();
    wait_for("float", move || obs.last_path().is_some_and(|p| !p.direct)).await;
    r.stop_pulling();
    r.player.stop();
}

/// A 24-bit track after a 16-bit one at the same rate: the output switches format at the
/// track boundary (after the first has played out), and both arrive integer for integer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_depth_at_the_same_rate_switches_the_dac_format() {
    let dac = FakeDac::typical(true);
    let mut r = rig_with(false, Some(dac.clone()), DspSettings::default()).await;
    let n1 = flac::noise(20_000, 16, 26);
    let n2 = flac::noise(20_000, 24, 27);
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(flac::encode(44_100, 16, &n1)));
        s.push_back(StreamPlan::whole(flac::encode(44_100, 24, &n2)));
    }
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMd", 1, 20).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();
    let runs = r.pulled.int_runs.lock().unwrap().clone();
    assert_eq!(
        runs.len(),
        2,
        "{:?}",
        runs.iter().map(|r| (r.0, r.1)).collect::<Vec<_>>()
    );
    assert_eq!(
        (runs[0].1, runs[1].1),
        (PcmEncoding::I16, PcmEncoding::I24Packed)
    );
    assert_eq!(runs[0].2, n1);
    assert_eq!(runs[1].2, n2);
    let encodings: Vec<_> = dac
        .applied()
        .into_iter()
        .flatten()
        .map(|o| o.encoding)
        .collect();
    assert_eq!(encodings, vec![PcmEncoding::I16, PcmEncoding::I24Packed]);
}

/// The platform refused the mixer attributes: float through the mixer, LMS's volume
/// applies, and the panel says why it isn't bit-perfect.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_mixer_falls_back_to_float_and_says_why() {
    let dac = FakeDac::typical(false);
    let mut r = rig_with(false, Some(dac.clone()), DspSettings::default()).await;
    let n = flac::noise(22_050, 16, 23);
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(flac::encode(48_000, 16, &n)));
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();
    let p = r.obs.last_path().unwrap();
    assert!(!p.bit_perfect && !p.direct && p.engine_bit_perfect);
    assert_eq!(p.not_bit_perfect, vec![NotBitPerfect::NotApplied]);
    assert_eq!(p.output_format, "32-bit float");
    let runs = r.pulled.int_runs.lock().unwrap().clone();
    assert_eq!(runs[0].1, PcmEncoding::Float);
    // Float pulled as 24-bit integers: still the file's samples (padded).
    assert_eq!(
        runs.iter().flat_map(|r| r.2.clone()).collect::<Vec<_>>(),
        shifted(&n, 16, 24)
    );
}

/// DSP on a bit-perfect DAC: the route stays direct (no Android resampling), the processed
/// audio is dithered onto the DAC's grid, and the panel says the DSP is why it isn't
/// bit-perfect.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dsp_on_a_dac_is_direct_but_not_bit_perfect() {
    let dac = FakeDac::typical(true);
    let dsp = DspSettings {
        enabled: true,
        preamp_db: -6.0,
        limiter: false,
        ..DspSettings::default()
    };
    let mut r = rig_with(false, Some(dac.clone()), dsp).await;
    let n = flac::noise(22_050, 16, 24);
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(flac::encode(44_100, 16, &n)));
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();
    let p = r.obs.last_path().unwrap();
    assert!(p.direct && !p.bit_perfect);
    assert_eq!(p.not_bit_perfect, vec![NotBitPerfect::DspActive]);
    assert!(p.stages.iter().any(|s| s.name.starts_with("Preamp")));
    assert!(
        p.stages
            .iter()
            .any(|s| s.name.starts_with("Dither to 16-bit"))
    );
    let runs = r.pulled.int_runs.lock().unwrap().clone();
    let got: Vec<i32> = runs.iter().flat_map(|r| r.2.clone()).collect();
    assert_eq!(got.len(), n.len());
    // About half the level, within the dither's ±1 LSB.
    let g = 10f64.powf(-6.0 / 20.0);
    for (o, i) in got.iter().zip(&n) {
        assert!(
            (f64::from(*o) - f64::from(*i) * g).abs() <= 1.5,
            "{o} vs {i}"
        );
    }
    // Turning DSP off again takes effect for the next audio: settings apply live.
    r.player.set_dsp(DspSettings::default());
}

/// LMS's volume at 25 % (0x4000 in 16.16).
fn audg_quarter() -> Vec<u8> {
    let mut p = vec![0u8; 18];
    p[8] = 1;
    p[9] = 255;
    p[10..14].copy_from_slice(&0x4000u32.to_be_bytes());
    p[14..18].copy_from_slice(&0x4000u32.to_be_bytes());
    encode_server_frame(*b"audg", &p)
}

fn loudness_dsp() -> DspSettings {
    DspSettings {
        enabled: true,
        loudness: true,
        ..DspSettings::default()
    }
}

/// Loudness-compensated volume on Android's mixer: LMS's volume at 25 % (−12 dB) brings
/// +3 dB of bass and +1.2 dB of treble, the panel shows the stage, and the limiter keeps
/// the result under its ceiling.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loudness_follows_lms_volume_on_the_mixer() {
    let mut r = rig_with(false, None, loudness_dsp()).await;
    let n = flac::noise(44_100, 16, 31);
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(flac::encode(44_100, 16, &n)));
    let mac = r.mac;
    r.send(audg_quarter()).await;
    r.send(strm_s(b'f', &mac)).await;
    let obs = r.obs.clone();
    wait_for("the loudness stage", move || {
        obs.last_path().is_some_and(|p| {
            p.stages
                .iter()
                .any(|s| s.name == "Loudness +3.0 dB bass, +1.2 dB treble")
        })
    })
    .await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();
    let p = r.obs.last_path().unwrap();
    let stage = p
        .stages
        .iter()
        .find(|s| s.name.starts_with("Loudness"))
        .unwrap();
    assert!(!stage.bit_transparent);
    assert!(p.dsp_active && !p.engine_bit_perfect);
    assert!(p.not_bit_perfect.contains(&NotBitPerfect::DspActive));
    let ceiling = 10f32.powf(-1.0 / 20.0) + 1e-6;
    let all = r.pulled.all();
    assert!(!all.is_empty());
    assert!(all.iter().all(|x| x.is_finite() && x.abs() <= ceiling));
    r.player.stop();
}

/// On a bit-perfect DAC the DAC's volume rules: loudness is bypassed, the file's integers
/// reach the DAC untouched, and the panel says loudness was bypassed (and still calls the
/// path bit-perfect).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loudness_is_bypassed_on_a_bit_perfect_dac() {
    let dac = FakeDac::typical(true);
    let mut r = rig_with(false, Some(dac.clone()), loudness_dsp()).await;
    let n = flac::noise(22_050, 16, 32);
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(flac::encode(44_100, 16, &n)));
    let mac = r.mac;
    r.send(audg_quarter()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();
    let p = r.obs.last_path().unwrap();
    assert!(p.direct && p.bit_perfect, "{:?}", p.not_bit_perfect);
    let stage = p
        .stages
        .iter()
        .find(|s| s.name.starts_with("Loudness"))
        .expect("the panel names the bypass");
    assert_eq!(stage.name, "Loudness bypassed (bit-perfect output)");
    assert!(stage.bit_transparent);
    let runs = r.pulled.int_runs.lock().unwrap().clone();
    let got: Vec<i32> = runs.iter().flat_map(|run| run.2.clone()).collect();
    assert_eq!(got, n, "integer for integer");
    r.player.stop();
}

/// Opus is advertised only by builds that decode it, and an Ogg Opus stream plays through
/// the whole player (gateway, decoder, pipeline, output).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opus_is_advertised_and_plays_end_to_end() {
    let mut r = rig(false).await;
    let helo = String::from_utf8_lossy(&r.h.lms.slim_payloads(b"HELO")[0][36..]).into_owned();
    assert_eq!(
        helo.contains("ops"),
        cfg!(feature = "opus"),
        "advertised exactly when built in: {helo}"
    );
    if !cfg!(feature = "opus") {
        return;
    }
    let fixture = include_bytes!("../../core/tests/fixtures/sine-997hz-stereo.opus").to_vec();
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(fixture));
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'u', &mac)).await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();
    let runs = r.pulled.runs.lock().unwrap().clone();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].0, 48_000, "Opus decodes at 48 kHz");
    // One second, sample-accurate (pre-skip and end trimming applied).
    assert_eq!(runs[0].1.len() / 2, 48_000);
    let peak = runs[0].1.iter().fold(0f32, |m, s| m.max(s.abs()));
    assert!((0.08..0.12).contains(&peak), "a −20 dBFS sine: {peak}");
    let p = r.obs.last_path().unwrap();
    assert_eq!(p.source_codec, "Opus");
    assert_eq!(p.verdict, SignalVerdict::LossySource);
    assert!(p.not_bit_perfect.contains(&NotBitPerfect::LossySource));
}

/// While this phone is the player, loudness compensation follows the phone's media volume
/// as well as LMS's level: 25 % in LMS (−12 dB) and the phone 28 dB down is the full 40 dB,
/// and the panel says what it follows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loudness_follows_the_phones_volume_with_lms_level() {
    let mut r = rig_with(false, None, loudness_dsp()).await;
    r.player.set_loudness_reference_db(Some(28.0));
    let n = flac::noise(44_100, 16, 33);
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(flac::encode(44_100, 16, &n)));
    let mac = r.mac;
    r.send(audg_quarter()).await;
    r.send(strm_s(b'f', &mac)).await;
    let obs = r.obs.clone();
    wait_for("loudness following the phone", move || {
        obs.last_path().is_some_and(|p| {
            p.stages.iter().any(|s| {
                s.name == "Loudness +10.0 dB bass, +4.0 dB treble (following the phone's volume)"
            })
        })
    })
    .await;
    // A headset that keeps its own volume: LMS's level alone again.
    r.player.set_loudness_reference_db(None);
    let obs = r.obs.clone();
    wait_for("loudness on LMS's level", move || {
        obs.last_path().is_some_and(|p| {
            p.stages
                .iter()
                .any(|s| s.name == "Loudness +3.0 dB bass, +1.2 dB treble")
        })
    })
    .await;
    assert_eq!(r.player.loudness_reference_db(), None);
    r.player.stop();
}

// --- Rolling cache, Phase A: spool, read-ahead, gaps, grace -----------------------------

/// The samples pulled so far must be exactly the start of `want`.
fn assert_prefix(got: &[f32], want: &[f32], what: &str) {
    assert!(
        got.len() <= want.len(),
        "{what}: more audio than there is ({} > {})",
        got.len(),
        want.len()
    );
    assert_bits_equal(got, &want[..got.len()], what);
}

/// Wait for the player to be connected again after a drop (statuses from `from` on).
async fn wait_reconnected(r: &Rig, from: usize, secs: u64) {
    for _ in 0..secs * 100 {
        let again = r.obs.statuses.lock().unwrap()[from..]
            .iter()
            .skip_while(|s| s.connection == PlayerConnection::Connected)
            .any(|s| s.connection == PlayerConnection::Connected);
        if again {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never connected again");
}

/// Read-ahead: the track is reported ready (`STMd`) as soon as it is in and a little of it
/// has been heard, so LMS sends the next one at once, and it is fully fetched long before
/// the current track ends. Both play gaplessly and bit-perfectly.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_ahead_fetches_the_next_track_long_before_the_current_one_ends() {
    let mut r = rig_opts(RigOpts {
        spool: true,
        ready_after_ms: Some(1000),
        pace: Some(4.0),
        ..RigOpts::default()
    })
    .await;
    let t1 = flac::encode(44_100, 16, &flac::noise(44_100 * 20, 16, 21));
    let t2 = flac::encode(44_100, 16, &flac::noise(44_100 * 5, 16, 22));
    let mut want = flac::decode(&t1).1;
    let t1_frames = want.len() / 2;
    want.extend(flac::decode(&t2).1);
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(t1));
        s.push_back(StreamPlan::whole(t2));
    }
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMd", 1, 20).await;
    let at_stmd = r.pulled.frames();
    assert!(
        at_stmd < t1_frames / 4,
        "STMd early: after {at_stmd} of {t1_frames} frames"
    );
    r.send(strm_s(b'f', &mac)).await;
    // Track 2 fully received (its DSCO) while track 1 still has most of its way to go.
    r.wait_event("DSCO", 2, 20).await;
    let at_fetched = r.pulled.frames();
    assert!(
        at_fetched < t1_frames / 2,
        "track 2 fetched after {at_fetched} of {t1_frames} frames of track 1"
    );
    let st = r.player.status();
    assert!(st.read_ahead);
    assert_eq!(st.resume_window_ms, 595_000, "asked for 600 s, granted");
    assert!(
        st.cushion_ms > 5_000,
        "the rest of track 1 and all of track 2 are on the phone: {} ms",
        st.cushion_ms
    );
    assert!(r.player.cushion_ms() > 0);
    r.wait_event("STMu", 1, 40).await;
    r.stop_pulling();
    assert_bits_equal(&r.pulled.all(), &want, "two tracks read ahead, gapless");
    let ev = r.h.lms.slim_events();
    assert_eq!(r.count("STMd"), 2, "{ev:?}");
    assert_eq!(r.count("STMs"), 2, "{ev:?}");
    assert_eq!(r.count("STMu"), 1, "{ev:?}");
    assert_eq!(r.count("HELO"), 1);
    // Every spool is gone once its track has been fed.
    assert!(spool_files(r.cache.as_ref().unwrap()).is_empty());
    r.player.stop();
}

/// Regression (#30, 2026-10-27): a phone with the rest of this track and the whole of the
/// next on it showed "1 min buffered ahead", counting down to nothing at each track's end.
/// Tracks under the core's input high-water mark (every MP3 or Opus track of ordinary
/// length) go into the core whole: the current track's input then ends, and the next track
/// is fed into the core's queued input rather than waiting in its spool. The cushion must
/// still count those bytes, and must not take them as decoded when it works out the byte
/// rate. Before and after the boundary, the figure is what is really left to hear.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cushion_counts_the_next_track_once_the_decoder_holds_it() {
    let mut r = rig_opts(RigOpts {
        spool: true,
        ready_after_ms: Some(1000),
        pace: Some(4.0),
        ..RigOpts::default()
    })
    .await;
    // Track 1 is far longer than the core decodes ahead (`OUTPUT_TARGET_SECS`), so for most
    // of it track 2 waits in the core's queued slot, as a four-minute MP3's next track does.
    let rate = 22_050usize;
    let t1_s = 60usize;
    let t2_s = 30usize;
    let t1 = flac::encode(rate as u32, 16, &flac::noise(rate * t1_s, 16, 61));
    let t2 = flac::encode(rate as u32, 16, &flac::noise(rate * t2_s, 16, 62));
    assert!(
        t1.len() < anywhere_core::player::INPUT_HIGH_WATER
            && t2.len() < anywhere_core::player::INPUT_HIGH_WATER,
        "each track fits in the core's input whole: {} and {} bytes",
        t1.len(),
        t2.len()
    );
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(t1));
        s.push_back(StreamPlan::whole(t2));
    }
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMd", 1, 20).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("DSCO", 2, 20).await;
    // Both tracks whole in the core (their spools fed and gone), with enough heard for a
    // byte rate.
    let cache = r.cache.clone().unwrap();
    wait_for("both spools fed to the core", move || {
        spool_files(&cache).is_empty()
    })
    .await;
    let pulled = r.pulled.clone();
    wait_for("two seconds heard", move || pulled.frames() >= rate * 2).await;
    let heard = r.pulled.frames();
    assert!(heard < rate * t1_s, "still in track 1: {heard} frames");
    let st = r.player.status();
    let left_ms = ((rate * (t1_s + t2_s) - heard) * 1000 / rate) as u64;
    assert!(
        st.cushion_ms >= left_ms * 85 / 100 && st.cushion_ms <= left_ms * 115 / 100,
        "the rest of track 1 and all of track 2 are on the phone: cushion {} ms, about {left_ms} ms left to hear",
        st.cushion_ms
    );
    // Into track 2, the figure is the rest of it: the hand-over did not inflate the rate.
    r.wait_event("STMs", 2, 30).await;
    let pulled = r.pulled.clone();
    wait_for("five seconds of track 2 heard", move || {
        pulled.frames() >= rate * (t1_s + 5)
    })
    .await;
    let heard = r.pulled.frames();
    let st = r.player.status();
    let left_ms = ((rate * (t1_s + t2_s) - heard) * 1000 / rate) as u64;
    assert!(
        st.cushion_ms >= left_ms * 85 / 100 && st.cushion_ms <= left_ms * 115 / 100,
        "the rest of track 2 is on the phone: cushion {} ms, about {left_ms} ms left to hear",
        st.cushion_ms
    );
    r.wait_event("STMu", 1, 60).await;
    r.stop_pulling();
    r.player.stop();
}

/// The phone loses its network for 90 s, five seconds before a track boundary, with a
/// grace of 120 s: the music carries on from the spool, bit for bit, across the boundary;
/// the session resumes (no new HELO, LMS never sees the player leave), and LMS hears about
/// track 2's start (`STMs`) once the phone is back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_90_second_gap_across_a_boundary_is_covered_and_the_session_resumes() {
    let mut r = rig_opts(RigOpts {
        proxy: true,
        spool: true,
        max_grace_s: Some(120),
        ready_after_ms: Some(1000),
        pace: Some(1.0),
        ..RigOpts::default()
    })
    .await;
    let rate = 22_050usize;
    let t1 = flac::encode(rate as u32, 16, &flac::noise(rate * 14, 16, 31));
    let t2 = flac::encode(rate as u32, 16, &flac::noise(rate * 105, 16, 32));
    assert!(
        t2.len() > anywhere_core::player::INPUT_HIGH_WATER,
        "more than the core holds: the spool covers the gap"
    );
    let mut want = flac::decode(&t1).1;
    let t1_frames = want.len() / 2;
    want.extend(flac::decode(&t2).1);
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(t1));
        s.push_back(StreamPlan::whole(t2));
    }
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMd", 1, 20).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("DSCO", 2, 20).await;
    assert_eq!(r.player.status().resume_window_ms, 115_000, "120 s granted");
    // Five seconds before the boundary, the network goes.
    let pulled = r.pulled.clone();
    wait_for("track 1 nearly over", move || {
        pulled.frames() >= t1_frames - rate * 5
    })
    .await;
    let proxy = r.proxy.as_ref().unwrap();
    let statuses = r.obs.statuses.lock().unwrap().len();
    let underruns = r.player.status().underruns;
    let stms_before = r.count("STMs");
    assert_eq!(stms_before, 1);
    proxy.set_down(true);
    let gap = std::time::Instant::now();
    while gap.elapsed() < Duration::from_secs(90) {
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(r.player.is_running());
        assert_eq!(r.count("STMs"), 1, "nothing reaches LMS in the gap");
    }
    let heard_in_gap = r.pulled.frames();
    assert!(
        heard_in_gap > t1_frames + rate * 80,
        "the music carried on into track 2: {heard_in_gap} frames"
    );
    assert_eq!(
        r.player.status().underruns,
        underruns,
        "not a moment of silence"
    );
    proxy.set_down(false);
    wait_reconnected(&r, statuses, 20).await;
    r.wait_event("STMs", 2, 10).await;
    r.stop_pulling();
    assert_prefix(&r.pulled.all(), &want, "audio across the gap");
    assert_eq!(r.count("HELO"), 1, "resumed, not a new session");
    assert_eq!(
        r.h.lms.slim_accepted.load(Ordering::SeqCst),
        1,
        "LMS never saw the player leave"
    );
    assert_eq!(r.h.lms.stream_requests(), 2, "nothing fetched twice");
    r.player.stop();
}

/// The jiffies of every `STMt` LMS has received, oldest first.
fn heartbeat_jiffies(r: &Rig) -> Vec<u32> {
    r.h.lms
        .slim_payloads(b"STAT")
        .iter()
        .filter_map(|p| anywhere_core::proto::Stat::parse(p).ok())
        .filter(|s| &s.event == b"STMt")
        .map(|s| s.jiffies)
        .collect()
}

/// Regression (live, 2026-10-15): when the session resumed after a long gap, the player
/// sent every heartbeat it had held meanwhile (about 250 after four minutes), all at once;
/// LMS re-based its clock for the player on each, a second apart, and the sync group's play
/// points went wrong. Across a 30 s gap, LMS hears only the gateway's heartbeats while the
/// phone is away and then fresh ones from the phone: nothing older than what it was
/// already told. The events of the track change in the gap (the next track's `STMs` and
/// `STMd`) still come.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn held_heartbeats_are_not_sent_after_a_gap_but_events_are() {
    let mut r = rig_opts(RigOpts {
        proxy: true,
        spool: true,
        max_grace_s: Some(120),
        ready_after_ms: Some(1000),
        pace: Some(1.0),
        ..RigOpts::default()
    })
    .await;
    let rate = 22_050usize;
    let t1 = flac::encode(rate as u32, 16, &flac::noise(rate * 6, 16, 51));
    let t2 = flac::encode(rate as u32, 16, &flac::noise(rate * 60, 16, 52));
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(t1));
        s.push_back(StreamPlan::whole(t2));
    }
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMd", 1, 20).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("DSCO", 2, 20).await;
    let pulled = r.pulled.clone();
    wait_for("two seconds heard", move || pulled.frames() >= rate * 2).await;
    assert_eq!(r.count("STMs"), 1, "track 2 starts only in the gap");
    let statuses = r.obs.statuses.lock().unwrap().len();
    let proxy = r.proxy.as_ref().unwrap();
    proxy.set_down(true);
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(r.count("STMs"), 1, "held until the session resumes");
    // What LMS has been told of the player's clock so far (by the gateway, lately).
    let told = heartbeat_jiffies(&r);
    let latest = *told.iter().max().unwrap();
    assert!(
        told.len() > 20,
        "the gateway kept LMS posted: {}",
        told.len()
    );
    proxy.set_down(false);
    let back = std::time::Instant::now();
    wait_reconnected(&r, statuses, 20).await;
    r.wait_event("STMs", 2, 10).await;
    r.wait_event("STMd", 2, 10).await;
    // A fresh heartbeat from the phone soon after the link is back.
    loop {
        let after = heartbeat_jiffies(&r);
        if after[told.len()..].iter().any(|j| *j > latest) {
            break;
        }
        assert!(
            back.elapsed() < Duration::from_millis(2_500),
            "no fresh heartbeat after the gap: {:?}",
            &after[told.len()..]
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let after = heartbeat_jiffies(&r);
    let stale: Vec<u32> = after[told.len()..]
        .iter()
        .copied()
        .filter(|j| *j < latest)
        .collect();
    assert!(
        stale.is_empty(),
        "{} heartbeats older than LMS already knew (latest {latest}): {stale:?}",
        stale.len()
    );
    assert!(
        after.len() - told.len() <= 8,
        "a heartbeat a second, not a burst: {}",
        after.len() - told.len()
    );
    assert_eq!(r.count("HELO"), 1, "resumed, not a new session");
    r.stop_pulling();
    r.player.stop();
}

/// A gap longer than what is buffered (the stream itself was slow, so little is on the
/// phone): the audio runs out (`STMo`), and when the network is back the stream resumes
/// where it was and playback recovers (`STMr`), with no audio lost or repeated.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gap_longer_than_the_buffer_reports_stmo_then_recovers_with_stmr() {
    let mut r = rig_opts(RigOpts {
        proxy: true,
        spool: true,
        max_grace_s: Some(120),
        pace: Some(1.0),
        ..RigOpts::default()
    })
    .await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100 * 6, 16, 41));
    let want = flac::decode(&track).1;
    let gate = Arc::new(tokio::sync::Notify::new());
    r.h.lms.streams.lock().unwrap().push_back(StreamPlan {
        body: track,
        gate_at: Some((256 * 1024, gate.clone())),
    });
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    let pulled = r.pulled.clone();
    wait_for("audio", move || pulled.frames() > 10_000).await;
    let statuses = r.obs.statuses.lock().unwrap().len();
    r.proxy.as_ref().unwrap().set_down(true);
    // The 1.5 s that arrived play out, then the output runs dry.
    for _ in 0..1000 {
        if r.player.status().underruns > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(r.player.status().underruns > 0, "the audio ran out");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(r.count("STMo"), 0, "held until the session resumes");
    r.proxy.as_ref().unwrap().set_down(false);
    wait_reconnected(&r, statuses, 20).await;
    r.wait_event("STMo", 1, 10).await;
    gate.notify_one();
    r.wait_event("STMr", 1, 30).await;
    r.wait_event("STMu", 1, 30).await;
    r.stop_pulling();
    let ev = r.h.lms.slim_events();
    let pos = |e: &str| ev.iter().position(|x| x == e).unwrap();
    assert!(pos("STMo") < pos("STMr"), "{ev:?}");
    assert_eq!(
        r.count("STMs"),
        1,
        "never a second STMs for one track: {ev:?}"
    );
    assert_eq!(r.count("HELO"), 1);
    assert_bits_equal(&r.pulled.all(), &want, "nothing lost or repeated");
}

/// A gap longer than the grace: the session is gone, so the player starts a new one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gap_longer_than_the_grace_starts_a_new_session() {
    let r = rig_opts(RigOpts {
        proxy: true,
        max_grace_s: Some(8),
        ..RigOpts::default()
    })
    .await;
    wait_for("grant known", || {
        r.player.status().resume_window_ms == 3_000
    })
    .await;
    let statuses = r.obs.statuses.lock().unwrap().len();
    r.proxy.as_ref().unwrap().set_down(true);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(r.count("HELO"), 1);
    r.proxy.as_ref().unwrap().set_down(false);
    wait_reconnected(&r, statuses, 20).await;
    wait_for("a new session's HELO", || r.count("HELO") == 2).await;
    assert_eq!(r.h.lms.slim_accepted.load(Ordering::SeqCst), 2);
    let helos = r.h.lms.slim_payloads(b"HELO");
    assert_eq!(helos[0][2..8], helos[1][2..8], "the same player");
    r.player.stop();
}

/// An older gateway (no `resume_grace` feature): the player doesn't ask, and resumes for
/// 55 s, inside the 60 s such a gateway holds a session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_an_older_gateway_the_resume_window_is_55_seconds() {
    let r = rig_opts(RigOpts {
        old_gateway: true,
        ..RigOpts::default()
    })
    .await;
    wait_for("connected", || {
        r.player.status().connection == PlayerConnection::Connected
    })
    .await;
    assert_eq!(r.player.status().resume_window_ms, 55_000);
    r.player.stop();
}

/// Regression (`strm f`): LMS drops the next track, already received and partly decoded,
/// while the current one is still playing. Only the current track is heard, to its end;
/// not a sample of the dropped track, though some of it had reached the output's queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn strm_f_drops_the_next_tracks_audio_and_keeps_the_current_one() {
    let mut r = rig_opts(RigOpts {
        spool: true,
        paused: true,
        ..RigOpts::default()
    })
    .await;
    // Track 1 is shorter than the output's queue (0.4 s), so it holds the start of track 2.
    let t1 = flac::encode(44_100, 16, &flac::noise(44_100 / 4, 16, 51));
    let t2 = flac::encode(44_100, 16, &flac::noise(44_100 * 2, 16, 52));
    let want = flac::decode(&t1).1;
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(t1));
        s.push_back(StreamPlan::whole(t2));
    }
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMd", 1, 20).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("DSCO", 2, 20).await;
    // Let the engine fill its queue with the end of track 1 and the start of track 2.
    tokio::time::sleep(Duration::from_millis(500)).await;
    // A little of track 1 is heard, so it is the audible track.
    let first = r.player.read_pcm(1024);
    assert_eq!(first.audio_samples, 2048);
    r.pulled
        .runs
        .lock()
        .unwrap()
        .push((first.sample_rate, first.samples.clone()));
    r.wait_event("STMs", 1, 10).await;
    r.send(strm_frame(b'f', b'0', "")).await;
    r.wait_event("STMf", 1, 10).await;
    r.pause_pull.store(false, Ordering::SeqCst);
    r.wait_event("STMu", 1, 20).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    r.stop_pulling();
    assert_bits_equal(&r.pulled.all(), &want, "track 1 alone, to its end");
    assert_eq!(r.count("STMs"), 1, "track 2 never started");
    r.player.stop();
}

/// Signing out stops the player and deletes its spools; nothing in them names the user,
/// server or track. Leftovers are cleared by `remove_stream_spools`, and refused outside
/// an absolute folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_out_clears_the_spools() {
    let mut r = rig_opts(RigOpts {
        spool: true,
        ..RigOpts::default()
    })
    .await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100 * 4, 16, 61));
    let gate = Arc::new(tokio::sync::Notify::new());
    r.h.lms.streams.lock().unwrap().push_back(StreamPlan {
        body: track,
        gate_at: Some((64 * 1024, gate.clone())),
    });
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    let cache = r.cache.clone().unwrap();
    let c = cache.clone();
    wait_for("a spool on disk", move || !spool_files(&c).is_empty()).await;
    for f in spool_files(&cache) {
        let rel = f
            .strip_prefix(&cache)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let parts: Vec<&str> = rel.split('/').collect();
        assert_eq!(parts.len(), 3, "{rel}");
        assert!(parts[0].len() == 32 && parts[0].bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(parts[1], "spool");
        assert!(
            parts[2]
                .trim_end_matches(".spool")
                .bytes()
                .all(|b| b.is_ascii_digit())
        );
        assert!(!rel.contains("alice"));
    }
    r.session.logout().await.unwrap();
    let obs = r.obs.clone();
    wait_for("stopped", move || {
        obs.saw(|s| matches!(s.connection, PlayerConnection::Stopped { .. }))
    })
    .await;
    let c = cache.clone();
    wait_for("spools deleted", move || spool_files(&c).is_empty()).await;
    gate.notify_one();

    // A leftover (a crash) is removed by the app's clean-up call.
    let dir = cache.join("0123456789abcdef0123456789abcdef").join("spool");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("7.spool"), b"x").unwrap();
    anywhere_mobile::remove_stream_spools(cache.to_string_lossy().into_owned()).unwrap();
    assert!(spool_files(&cache).is_empty());
    assert!(anywhere_mobile::remove_stream_spools("relative/cache".into()).is_err());
    assert!(anywhere_mobile::remove_stream_spools("/tmp/../etc".into()).is_err());
}

/// With no network, the player stops trying to reconnect (each try costs battery), and
/// tries at once when the network is back, resuming the session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_network_pauses_reconnecting_and_its_return_reconnects_at_once() {
    let r = rig_opts(RigOpts {
        proxy: true,
        max_grace_s: Some(120),
        ..RigOpts::default()
    })
    .await;
    wait_for("connected", || {
        r.player.status().connection == PlayerConnection::Connected
    })
    .await;
    let statuses = r.obs.statuses.lock().unwrap().len();
    let proxy = r.proxy.as_ref().unwrap();
    proxy.set_down(true);
    r.player.set_network_available(false);
    wait_for("dropped", || {
        matches!(
            r.player.status().connection,
            PlayerConnection::Reconnecting { .. }
        )
    })
    .await;
    let tries = proxy.accepted.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(
        proxy.accepted.load(Ordering::SeqCst),
        tries,
        "no attempts without a network"
    );
    proxy.set_down(false);
    let back = std::time::Instant::now();
    r.player.set_network_available(true);
    wait_reconnected(&r, statuses, 5).await;
    assert!(
        back.elapsed() < Duration::from_secs(2),
        "reconnected at once, not after a backoff"
    );
    assert_eq!(r.count("HELO"), 1, "resumed");
    r.player.stop();
}

/// Robustness: the network coming and going at random, with LMS starting, flushing and
/// trimming streams meanwhile, never brings the player down.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn random_cuts_and_resumes_never_panic() {
    let mut r = rig_opts(RigOpts {
        proxy: true,
        spool: true,
        max_grace_s: Some(30),
        ready_after_ms: Some(200),
        pace: Some(2.0),
        ..RigOpts::default()
    })
    .await;
    let mut rng = Rng(0x5eed_cafe_f00d_1234);
    let mac = r.mac;
    r.send(audg_full()).await;
    for i in 0..60 {
        match rng.next() % 9 {
            0 => r.proxy.as_ref().unwrap().cut_all(),
            1 => r.proxy.as_ref().unwrap().set_down(true),
            2 => r.proxy.as_ref().unwrap().set_down(false),
            3 => r.player.set_network_available(rng.next().is_multiple_of(2)),
            4 | 5 => {
                let secs = 1 + (rng.next() % 3) as usize;
                let body = flac::encode(44_100, 16, &flac::noise(44_100 * secs, 16, i));
                let gate_at = rng.next().is_multiple_of(3).then(|| {
                    let g = Arc::new(tokio::sync::Notify::new());
                    g.notify_one();
                    ((rng.next() % body.len() as u64) as usize, g)
                });
                r.h.lms
                    .streams
                    .lock()
                    .unwrap()
                    .push_back(StreamPlan { body, gate_at });
                let _ = r.lms.write_all(&strm_s(b'f', &mac)).await;
            }
            6 => {
                let _ = r.lms.write_all(&strm_frame(b'f', b'0', "")).await;
            }
            7 => {
                let _ = r.lms.write_all(&strm_frame(b'q', b'0', "")).await;
            }
            _ => {
                let _ = r.lms.write_all(&strm_frame(b't', b'0', "")).await;
            }
        }
        tokio::time::sleep(Duration::from_millis(rng.next() % 300)).await;
        assert!(r.player.is_running(), "step {i}");
    }
    r.proxy.as_ref().unwrap().set_down(false);
    r.player.set_network_available(true);
    wait_for("connected in the end", || {
        r.player.status().connection == PlayerConnection::Connected
    })
    .await;
    assert!(r.player.is_running());
    r.player.stop();
    let c = r.cache.clone().unwrap();
    wait_for("spools deleted on stop", move || spool_files(&c).is_empty()).await;
}

// --- Rejoining a sync group after a gap (A6) ---------------------------------------------

/// What happens around the gap, in [`grouped_gap`].
#[derive(Clone, Copy, PartialEq, Debug)]
enum GroupGap {
    /// The others play on through the gap; LMS's own `time` lags at the stall point.
    Playing,
    /// Not in a group at all.
    Alone,
    /// The group moved on to another track during the gap.
    TrackChanged,
    /// Someone paused the group during the gap.
    Paused,
    /// The track is shorter than where the others would be now.
    PastTheEnd,
    /// LMS never said where the track is in the queue (a radio stream).
    PositionUnknown,
    /// LMS is slow to answer the rejoin's check, and the player is stopped meanwhile.
    StoppedWhileAsking,
}

/// What [`grouped_gap`] saw.
struct GroupGapSeen {
    rig: Rig,
    /// How far into the track the output stopped (s), and when.
    stalled_at_s: f64,
    stalled: std::time::Instant,
    /// The `time` commands the player sent LMS by itself, with when each was seen.
    seeks: Vec<(serde_json::Value, std::time::Instant)>,
    /// Whether it asked LMS's own `time ?`.
    asked_time: bool,
    /// `STMo` and `STMr` LMS heard, from the stall on.
    stmo: usize,
    stmr: usize,
}

/// The track at queue position 0 (30 s long, LMS says) plays; only the first 256 KiB of
/// its stream arrive (about 3 s). The network goes until the output has run dry, stays down
/// 3 s more, and comes back; then the rest of the stream arrives, only about a second more
/// (the stream is cut short so that too little arrives to skip the stall, and a grouped
/// player has LMS restart the group). The player is in a sync group unless `case` is
/// `Alone`; LMS's status during the gap follows `case`.
async fn grouped_gap(case: GroupGap) -> GroupGapSeen {
    let mut r = rig_opts(RigOpts {
        proxy: true,
        spool: true,
        max_grace_s: Some(120),
        pace: Some(1.0),
        ..RigOpts::default()
    })
    .await;
    let me = format_mac(&r.mac);
    if case != GroupGap::Alone {
        r.h.lms
            .syncs
            .members
            .lock()
            .unwrap()
            .insert(me.clone(), HOME_PLAYER.to_string());
    }
    let remote = u8::from(case == GroupGap::PositionUnknown);
    let status = |mode: &str, time: f64, cur: u32, id: u64, duration: f64| {
        serde_json::json!({"mode": mode, "time": time, "playlist_cur_index": cur.to_string(),
            "playlist_loop": [{"playlist index": cur, "id": id, "duration": duration,
                "remote": remote}]})
    };
    *r.h.lms.status.lock().unwrap() = Some(status("play", 0.0, 0, 1, 30.0));
    let rate = 22_050usize;
    let track = flac::encode(rate as u32, 16, &flac::noise(rate * 4, 16, 71));
    let gate = Arc::new(tokio::sync::Notify::new());
    r.h.lms.streams.lock().unwrap().push_back(StreamPlan {
        body: track,
        gate_at: Some((256 * 1024, gate.clone())),
    });
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    let pulled = r.pulled.clone();
    wait_for("audio", move || pulled.frames() > 10_000).await;
    // The player has asked LMS about the track (and its group).
    let lms = &r.h.lms;
    wait_for("the track's position", || {
        lms.rpc_calls()
            .iter()
            .any(|p| p[0] == me.as_str() && p[1][0] == "status" && p[1][1] == "-")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let calls_before = r.h.lms.rpc_calls().len();
    let statuses = r.obs.statuses.lock().unwrap().len();
    r.proxy.as_ref().unwrap().set_down(true);
    for _ in 0..1000 {
        if r.player.status().underruns > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(r.player.status().underruns > 0, "the audio ran out");
    let stalled = std::time::Instant::now();
    let stalled_at_s = r.pulled.frames() as f64 / rate as f64;
    let events_before = r.h.lms.slim_events().len();
    // Meanwhile, at LMS (`time` lags at the stall point, as LMS's does for a silent master).
    *r.h.lms.status.lock().unwrap() = Some(match case {
        GroupGap::TrackChanged => status("play", 1.0, 1, 2, 30.0),
        GroupGap::Paused => status("pause", 1.0, 0, 1, 30.0),
        GroupGap::PastTheEnd => status("play", 1.0, 0, 1, stalled_at_s + 4.0),
        _ => status("play", 1.0, 0, 1, 30.0),
    });
    tokio::time::sleep(Duration::from_secs(3)).await;
    r.proxy.as_ref().unwrap().set_down(false);
    wait_reconnected(&r, statuses, 20).await;
    let stream_status = |p: &serde_json::Value| {
        p[0] == me.as_str() && p[1] == serde_json::json!(["status", "-", "2", "tags:xed"])
    };
    let checks_before =
        r.h.lms
            .rpc_calls()
            .iter()
            .filter(|p| stream_status(p))
            .count();
    if case == GroupGap::StoppedWhileAsking {
        r.h.lms.hold_status();
    }
    gate.notify_one();
    let resumed = std::time::Instant::now();
    // The player waits up to 2 s for audio to skip the stall, then decides.
    let mut seeks: Vec<(serde_json::Value, std::time::Instant)> = Vec::new();
    let mut checks = checks_before;
    let mut stopped = false;
    // Long enough for a loaded CI runner (the decision came after 6 s there once); a case
    // that expects a seek stops watching 1.5 s after the first one, so quick runs stay quick
    // and a second seek in that time is still seen.
    let watch = if case == GroupGap::StoppedWhileAsking {
        10
    } else {
        20
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(watch);
    while std::time::Instant::now() < deadline {
        let calls = r.h.lms.rpc_calls();
        let now_checks = calls.iter().filter(|p| stream_status(p)).count();
        // The rejoin's check comes once the 2 s wait for audio is over; anything sooner
        // (the reconnect's own look at the track) is answered at once. Stop the player
        // while LMS is slow to answer the rejoin, and answer while it is still leaving.
        if case == GroupGap::StoppedWhileAsking && !stopped {
            if resumed.elapsed() < Duration::from_millis(1500) {
                r.h.lms.release_status();
                r.h.lms.hold_status();
                checks = now_checks;
            } else if now_checks > checks {
                tokio::time::sleep(Duration::from_millis(100)).await;
                r.player.stop();
                tokio::time::sleep(Duration::from_millis(30)).await;
                r.h.lms.release_status();
                stopped = true;
            }
        }
        for c in &calls[calls_before..] {
            if c[0] == me.as_str()
                && c[1][0] == "time"
                && c[1][1] != "?"
                && !seeks.iter().any(|(s, _)| s == &c[1])
            {
                seeks.push((c[1].clone(), std::time::Instant::now()));
            }
        }
        if case != GroupGap::StoppedWhileAsking
            && seeks
                .first()
                .is_some_and(|(_, at)| at.elapsed() > Duration::from_millis(1500))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let asked_time = r.h.lms.rpc_calls()[calls_before..]
        .iter()
        .any(|p| p[0] == me.as_str() && p[1] == serde_json::json!(["time", "?"]));
    let ev = r.h.lms.slim_events();
    let since = &ev[events_before.min(ev.len())..];
    let stmo = since.iter().filter(|e| *e == "STMo").count();
    let stmr = since.iter().filter(|e| *e == "STMr").count();
    GroupGapSeen {
        rig: r,
        stalled_at_s,
        stalled,
        seeks,
        asked_time,
        stmo,
        stmr,
    }
}

/// Regression (live check, 2026-10-13): a grouped player that rejoins after a gap doesn't
/// send LMS the underrun (`STMo`) it held through the gap, which made LMS pause the whole
/// group for 4 to 15 s, nor its recovery (`STMr`); and it has LMS restart the group where
/// the others are now (where it stopped plus the time stalled), not at LMS's lagging
/// `time ?` (which moved the group 14 s back).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_grouped_player_rejoins_without_pausing_the_group_or_moving_it_back() {
    let seen = grouped_gap(GroupGap::Playing).await;
    assert_eq!(seen.stmo, 0, "the stale STMo never reached LMS");
    assert_eq!(seen.stmr, 0, "nor its recovery");
    assert!(!seen.asked_time, "LMS's own (lagging) time wasn't used");
    assert_eq!(seen.seeks.len(), 1, "{:?}", seen.seeks);
    let (cmd, at) = &seen.seeks[0];
    let t: f64 = cmd[1].as_str().unwrap().parse().unwrap();
    let want = seen.stalled_at_s + at.duration_since(seen.stalled).as_secs_f64();
    assert!(
        (t - want).abs() < 0.5,
        "restarted at {t} s; stalled at {} s, the others at {want} s",
        seen.stalled_at_s
    );
    assert!(t > seen.stalled_at_s + 3.0, "moved forward, past the gap");
    let me = format_mac(&seen.rig.mac);
    assert!(
        seen.rig
            .h
            .lms
            .rpc_calls()
            .iter()
            .any(|p| p[0] == me.as_str()
                && p[1] == serde_json::json!(["status", "-", "2", "tags:xed"])),
        "the track was checked with LMS first"
    );
    seen.rig.player.stop();
}

/// Negative: alone, the underrun held through the gap reaches LMS as before, and nothing
/// is restarted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn alone_the_held_underrun_still_reaches_lms() {
    let seen = grouped_gap(GroupGap::Alone).await;
    assert_eq!(seen.stmo, 1, "{:?}", seen.rig.h.lms.slim_events());
    assert!(seen.seeks.is_empty(), "{:?}", seen.seeks);
    assert!(!seen.asked_time);
    seen.rig.player.stop();
}

/// Negative: the group moved on to another track during the gap: no seek, which would land
/// in the wrong track.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_grouped_rejoin_does_not_seek_a_changed_track() {
    let seen = grouped_gap(GroupGap::TrackChanged).await;
    assert!(seen.seeks.is_empty(), "{:?}", seen.seeks);
    assert_eq!(seen.stmo, 0);
    seen.rig.player.stop();
}

/// Negative: the group was paused during the gap: the others aren't where the time
/// stalled says, so nothing moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_grouped_rejoin_does_not_seek_a_paused_group() {
    let seen = grouped_gap(GroupGap::Paused).await;
    assert!(seen.seeks.is_empty(), "{:?}", seen.seeks);
    seen.rig.player.stop();
}

/// The others would be past the end of the track by now: no seek past its end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_grouped_rejoin_does_not_seek_past_the_end() {
    let seen = grouped_gap(GroupGap::PastTheEnd).await;
    assert!(seen.seeks.is_empty(), "{:?}", seen.seeks);
    seen.rig.player.stop();
}

/// Without the track's queue position (a radio stream), the player falls back on LMS's own
/// `time ?`, as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_grouped_rejoin_without_a_known_position_asks_lms_where_the_group_is() {
    let seen = grouped_gap(GroupGap::PositionUnknown).await;
    assert!(seen.asked_time, "LMS was asked where the group is");
    let cmds: Vec<_> = seen.seeks.iter().map(|(c, _)| c.clone()).collect();
    assert_eq!(cmds, vec![serde_json::json!(["time", "1.000"])]);
    assert_eq!(seen.stmo, 0);
    seen.rig.player.stop();
}

/// M9 regression: a rejoin waiting on a slow LMS is dropped when the player is stopped; the
/// other speakers in the group are not moved afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_during_a_grouped_rejoin_moves_nobody() {
    let seen = grouped_gap(GroupGap::StoppedWhileAsking).await;
    let me = format_mac(&seen.rig.mac);
    assert!(
        seen.rig
            .h
            .lms
            .rpc_calls()
            .iter()
            .any(|p| p[0] == me.as_str()
                && p[1] == serde_json::json!(["status", "-", "2", "tags:xed"])),
        "the rejoin asked LMS"
    );
    assert!(!seen.rig.player.is_running());
    assert!(seen.seeks.is_empty(), "{:?}", seen.seeks);
}

/// Negative: after a grouped rejoin dropped the stale `STMo`, a real underrun with the link
/// up is reported to LMS as usual.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_real_underrun_after_a_grouped_rejoin_is_still_reported() {
    let seen = grouped_gap(GroupGap::Playing).await;
    assert_eq!(seen.stmo, 0);
    let mut r = seen.rig;
    // The rest of the stream plays after the stall (so audio flows again); then a new track
    // starves with the link up. The output pulls in the background, so under load the half
    // second may not have been pulled yet when the gap helper returns: wait for it.
    let pulled = r.pulled.clone();
    let after = seen.stalled_at_s + 0.5;
    common::wait_for("audio to flow again after the stall", || {
        pulled.frames() as f64 / 22_050.0 > after
    })
    .await;
    let gate = Arc::new(tokio::sync::Notify::new());
    let track = flac::encode(22_050, 16, &flac::noise(22_050 * 10, 16, 72));
    r.h.lms.streams.lock().unwrap().push_back(StreamPlan {
        body: track,
        gate_at: Some((256 * 1024, gate.clone())),
    });
    let mac = r.mac;
    r.send(strm_frame(b'q', b'0', "")).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMo", 1, 20).await;
    gate.notify_one();
    r.player.stop();
}

// --- Restarting after a gap longer than the grace (the owner's decision 3) ---------------

/// What happens around a gap longer than the grace, in [`gap_beyond_the_grace`].
#[derive(Clone, Copy, PartialEq)]
enum BeyondGrace {
    /// Playing throughout; LMS shows the track stopped where it was.
    Playing,
    /// The queue changed meanwhile: another track at that position.
    QueueChanged,
    /// The user stopped playback (LMS's `strm q`) before the link went.
    StoppedFirst,
    /// The user held the output (paused on the phone) during the gap.
    HeldInGap,
}

/// A track plays (it sits at queue position 2), then the network goes for longer than the
/// 8 s grace. Returns the rig, how much had been heard when the network went and when it
/// came back (seconds), and the playback commands the player then sent LMS by itself.
async fn gap_beyond_the_grace(case: BeyondGrace) -> (Rig, f64, f64, Vec<serde_json::Value>) {
    let mut r = rig_opts(RigOpts {
        proxy: true,
        spool: true,
        max_grace_s: Some(8),
        pace: Some(1.0),
        ..RigOpts::default()
    })
    .await;
    let rate = 22_050usize;
    let at = |cur: &str, id: u64, mode: &str| {
        serde_json::json!({"mode": mode, "time": 0, "playlist_cur_index": cur,
            "playlist_loop": [{"playlist index": 2, "id": id, "duration": 30}]})
    };
    *r.h.lms.status.lock().unwrap() = Some(at("2", 1, "play"));
    wait_for("grant known", || {
        r.player.status().resume_window_ms == 3_000
    })
    .await;
    let track = flac::encode(rate as u32, 16, &flac::noise(rate * 30, 16, 81));
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track));
    let mac = r.mac;
    let me = format_mac(&mac);
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMs", 1, 20).await;
    let pulled = r.pulled.clone();
    wait_for("3 s heard", move || pulled.frames() >= rate * 3).await;
    // The player has asked LMS where the track is.
    let lms = &r.h.lms;
    wait_for("the track's position", || {
        lms.rpc_calls()
            .iter()
            .any(|p| p[0] == me.as_str() && p[1][0] == "status" && p[1][1] == "-")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    if case == BeyondGrace::StoppedFirst {
        r.send(strm_frame(b'q', b'0', "")).await;
        r.wait_event("STMf", 1, 10).await;
    }
    // Meanwhile LMS loses the player (the session expires) and shows it stopped.
    *r.h.lms.status.lock().unwrap() = Some(match case {
        BeyondGrace::QueueChanged => at("2", 9, "stop"),
        _ => at("2", 1, "stop"),
    });
    let heard_at_cut = r.pulled.frames() as f64 / rate as f64;
    let proxy = r.proxy.as_ref().unwrap();
    proxy.set_down(true);
    if case == BeyondGrace::HeldInGap {
        tokio::time::sleep(Duration::from_secs(2)).await;
        r.player.set_hold(true);
    }
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(r.count("HELO"), 1);
    proxy.set_down(false);
    wait_for("a new session's HELO", || r.count("HELO") == 2).await;
    let heard_at_return = r.pulled.frames() as f64 / rate as f64;
    // The restart comes a second after the new session; give it ample time.
    tokio::time::sleep(Duration::from_secs(4)).await;
    let sent: Vec<serde_json::Value> =
        r.h.lms
            .rpc_calls()
            .into_iter()
            .filter(|p| p[0] == me.as_str() && (p[1][0] == "playlist" || p[1][0] == "time"))
            .map(|p| p[1].clone())
            .collect();
    (r, heard_at_cut, heard_at_return, sent)
}

/// A gap longer than the grace while playing: on the new session the player restarts the
/// same track (by its queue position, checked with LMS first) at the point last heard, and
/// LMS's new stream plays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gap_longer_than_the_grace_restarts_the_same_track_where_it_was() {
    let (mut r, at_cut, at_return, sent) = gap_beyond_the_grace(BeyondGrace::Playing).await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], serde_json::json!(["playlist", "index", "2"]));
    assert_eq!(sent[1][0], "time");
    let t: f64 = sent[1][1].as_str().unwrap().parse().unwrap();
    assert!(
        t > at_cut + 5.0 && t < at_return + 1.0,
        "restarted at {t} s: heard {at_cut} s at the cut, {at_return} s at the return"
    );
    let me = format_mac(&r.mac);
    assert!(
        r.h.lms
            .rpc_calls()
            .iter()
            .any(|p| p[0] == me.as_str()
                && p[1] == serde_json::json!(["status", "2", "1", "tags:x"])),
        "the position was checked with LMS first"
    );
    // LMS streams it again on the new connection, and it plays.
    let track = flac::encode(22_050, 16, &flac::noise(22_050 * 5, 16, 82));
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track));
    r.lms = r.h.lms.slim_conn().await;
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMs", 2, 20).await;
    r.player.stop();
}

/// Negative: the queue changed during the gap (another track at that position), so the
/// player leaves LMS alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gap_longer_than_the_grace_does_not_restart_a_changed_queue() {
    let (r, _, _, sent) = gap_beyond_the_grace(BeyondGrace::QueueChanged).await;
    assert!(sent.is_empty(), "{sent:?}");
    r.player.stop();
}

/// Negative: the user had stopped playback before the gap, so nothing is restarted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gap_longer_than_the_grace_after_a_stop_restarts_nothing() {
    let (r, _, _, sent) = gap_beyond_the_grace(BeyondGrace::StoppedFirst).await;
    assert!(sent.is_empty(), "{sent:?}");
    r.player.stop();
}

/// Negative: the user paused on the phone during the gap, so nothing is restarted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gap_longer_than_the_grace_held_by_the_user_restarts_nothing() {
    let (r, _, _, sent) = gap_beyond_the_grace(BeyondGrace::HeldInGap).await;
    assert!(sent.is_empty(), "{sent:?}");
    r.player.stop();
}

// ---------------------------------------------------------------------------------------
// The replay cache (rolling cache Phase B)
// ---------------------------------------------------------------------------------------

/// Every replay-cache file under `root` (any depth).
fn cache_files(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "bin") {
                out.push(p);
            }
        }
    }
    out
}

const GIB: u64 = 1024 * 1024 * 1024;

/// A rig that spools and keeps a 1 GiB replay cache, behind a counting proxy.
async fn cache_rig(downloads: bool) -> Rig {
    rig_opts(RigOpts {
        spool: true,
        counting: true,
        cache_bytes: GIB,
        downloads: Some(downloads),
        ..RigOpts::default()
    })
    .await
}

/// Play `track` once to its end (`STMu` number `n`).
async fn play_once(r: &mut Rig, n: usize) {
    let mac = r.mac;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", n, 30).await;
}

/// A replay downloads only the stream's first bytes: the rest comes from the cache, checked
/// by its hash, and the audio is bit-identical; the status and the signal path say so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replay_plays_from_the_cache_bit_identically() {
    let mut r = cache_rig(true).await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100 * 3, 16, 71));
    assert!(track.len() > 400_000);
    let once = flac::decode(&track).1;
    let mut want = once.clone();
    want.extend(once.iter().copied());
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(track.clone()));
        s.push_back(StreamPlan::whole(track.clone()));
    }
    r.send(audg_full()).await;
    play_once(&mut r, 1).await;
    let p = r.player.clone();
    wait_for("kept", move || p.stream_cache_totals().count == 1).await;
    let t = r.player.stream_cache_totals();
    assert_eq!(t.bytes, track.len() as u64, "the whole stream");
    let cache = r.cache.clone().unwrap();
    let files = cache_files(&cache);
    assert_eq!(files.len(), 1);
    assert_eq!(std::fs::read(&files[0]).unwrap(), track);
    // Named by a fingerprint, in this user's scope: nothing says what it is.
    let rel = files[0]
        .strip_prefix(&cache)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let parts: Vec<&str> = rel.split('/').collect();
    assert_eq!(parts.len(), 3, "{rel}");
    assert_eq!(parts[1], "stream-cache");
    let name = parts[2].trim_end_matches(".bin");
    assert!(name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()));
    let index =
        std::fs::read_to_string(cache.join(parts[0]).join("stream-cache/index.json")).unwrap();
    assert!(
        !index.contains("alice") && !index.contains("127.0.0.1"),
        "{index}"
    );
    assert!(spool_files(&cache).is_empty(), "no spool left");
    assert!(
        !r.obs.saw(|s| s.from_cache),
        "the first play came from the network"
    );

    // The replay.
    let before = r.proxy.as_ref().unwrap().down_bytes.load(Ordering::SeqCst);
    play_once(&mut r, 2).await;
    r.stop_pulling();
    let downloaded = r.proxy.as_ref().unwrap().down_bytes.load(Ordering::SeqCst) - before;
    // At most the first 96 KiB (`?limit=`: the fingerprint's 64 KiB after the header),
    // plus the player socket's traffic: a fraction of the track.
    assert!(
        downloaded < 96 * 1024 + 16 * 1024,
        "downloaded {downloaded} of {} bytes",
        track.len()
    );
    assert_bits_equal(
        &r.pulled.all(),
        &want,
        "played twice, the second from the cache",
    );
    assert!(r.obs.saw(|s| s.from_cache), "the status says so");
    assert!(
        r.obs
            .paths
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .any(|p| p.from_cache),
        "the signal path says so"
    );
    assert_eq!(r.player.stream_cache_totals().count, 1, "not kept twice");
    assert_eq!(r.count("STMd"), 2);
    assert_eq!(r.count("HELO"), 1);
    // LMS was never told of bytes it didn't send.
    let told =
        r.h.lms
            .slim_payloads(b"STAT")
            .iter()
            .map(|p| u64::from_be_bytes(p[15..23].try_into().unwrap()))
            .max()
            .unwrap();
    assert!(told <= track.len() as u64);
    assert!(spool_files(&cache).is_empty());
    r.player.stop();
}

/// A cached file that was changed on the phone fails its hash check: it is deleted and the
/// replay comes from the network, still bit-identical.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tampered_entry_falls_back_to_the_network() {
    let mut r = cache_rig(true).await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100 * 3, 16, 72));
    let once = flac::decode(&track).1;
    let mut want = once.clone();
    want.extend(once.iter().copied());
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(track.clone()));
        s.push_back(StreamPlan::whole(track.clone()));
    }
    r.send(audg_full()).await;
    play_once(&mut r, 1).await;
    let p = r.player.clone();
    wait_for("kept", move || p.stream_cache_totals().count == 1).await;
    let cache = r.cache.clone().unwrap();
    let file = cache_files(&cache).pop().unwrap();
    // One byte changed well past the fingerprint: the same length and first bytes.
    let mut bytes = std::fs::read(&file).unwrap();
    let at = bytes.len() - 1000;
    bytes[at] ^= 0x5a;
    std::fs::write(&file, &bytes).unwrap();

    let before = r.proxy.as_ref().unwrap().down_bytes.load(Ordering::SeqCst);
    play_once(&mut r, 2).await;
    r.stop_pulling();
    let downloaded = r.proxy.as_ref().unwrap().down_bytes.load(Ordering::SeqCst) - before;
    assert!(
        downloaded >= track.len() as u64,
        "from the network: {downloaded}"
    );
    assert_bits_equal(&r.pulled.all(), &want, "the tampered copy was never played");
    assert!(!r.obs.saw(|s| s.from_cache));
    // The tampered copy went; the replay, received whole, is kept in its place.
    let p = r.player.clone();
    wait_for("kept again", move || p.stream_cache_totals().count == 1).await;
    assert_eq!(
        std::fs::read(cache_files(&cache).pop().unwrap()).unwrap(),
        track
    );
    r.player.stop();
}

/// Without the download permission (the owner's decision 1) nothing is kept: the spools go
/// once played, and a cache left from before is deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_download_permission_no_cache_is_kept() {
    let mut r = cache_rig(false).await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100 * 2, 16, 73));
    let want = flac::decode(&track).1;
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track.clone()));
    r.send(audg_full()).await;
    play_once(&mut r, 1).await;
    r.stop_pulling();
    assert_bits_equal(&r.pulled.all(), &want, "plays as usual");
    tokio::time::sleep(Duration::from_millis(200)).await;
    let cache = r.cache.clone().unwrap();
    assert!(cache_files(&cache).is_empty());
    assert!(spool_files(&cache).is_empty());
    assert_eq!(r.player.stream_cache_totals().count, 0);
    r.player.stop();
}

/// Losing the download permission deletes what was kept, at the next start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn losing_the_download_permission_deletes_the_cache() {
    let mut r = cache_rig(true).await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100 * 2, 16, 74));
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track));
    r.send(audg_full()).await;
    play_once(&mut r, 1).await;
    let p = r.player.clone();
    wait_for("kept", move || p.stream_cache_totals().count == 1).await;
    r.player.stop();
    let p = r.player.clone();
    wait_for("stopped", move || !p.is_running()).await;
    assert_eq!(
        r.player.stream_cache_totals().count,
        1,
        "kept while stopped"
    );
    r.h.accounts.set_downloads("alice", false, None).unwrap();
    r.player.start(r.obs.clone()).unwrap();
    let p = r.player.clone();
    wait_for("deleted", move || p.stream_cache_totals().count == 0).await;
    assert!(cache_files(r.cache.as_ref().unwrap()).is_empty());
    r.player.stop();
}

/// M10 regression: a gateway that sends more than `?limit=` asked for, and whose body then
/// breaks, must not leave the track waiting for ever: the retry carries on from where the
/// stream broke and the track plays to its end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn more_than_the_first_bytes_then_a_break_still_finishes_the_track() {
    let mut r = rig_opts(RigOpts {
        spool: true,
        counting: true,
        ignore_limit: true,
        cache_bytes: GIB,
        downloads: Some(true),
        max_grace_s: Some(120),
        ..RigOpts::default()
    })
    .await;
    // Something in the cache, so the next stream is asked for its first bytes only.
    let t1 = flac::encode(44_100, 16, &flac::noise(44_100 * 2, 16, 81));
    let t2 = flac::encode(44_100, 16, &flac::noise(44_100 * 3, 16, 82));
    assert!(t2.len() > 300_000);
    let gate = Arc::new(tokio::sync::Notify::new());
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(t1));
        s.push_back(StreamPlan {
            body: t2,
            gate_at: Some((256 * 1024, gate.clone())),
        });
    }
    r.send(audg_full()).await;
    play_once(&mut r, 1).await;
    let p = r.player.clone();
    wait_for("kept", move || p.stream_cache_totals().count == 1).await;
    let before = r.proxy.as_ref().unwrap().down_bytes.load(Ordering::SeqCst);
    let mac = r.mac;
    r.send(strm_s(b'f', &mac)).await;
    // Well past the first bytes (96 KiB) before the break.
    let proxy = r.proxy.as_ref().unwrap();
    wait_for("past the first bytes", || {
        proxy.down_bytes.load(Ordering::SeqCst) - before > 200 * 1024
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let statuses = r.obs.statuses.lock().unwrap().len();
    r.proxy.as_ref().unwrap().cut_all();
    wait_reconnected(&r, statuses, 20).await;
    gate.notify_one();
    r.wait_event("STMd", 2, 30).await;
    r.player.stop();
}

/// H1 regression: Settings asking for the totals while no player holds the cache open
/// (stopped, "Play on this phone" off) must not empty it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn totals_with_no_player_running_keep_the_cache() {
    let mut r = cache_rig(true).await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100 * 2, 16, 78));
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track.clone()));
    r.send(audg_full()).await;
    play_once(&mut r, 1).await;
    let p = r.player.clone();
    wait_for("kept", move || p.stream_cache_totals().count == 1).await;
    r.stop_pulling();
    r.player.stop();
    let p = r.player.clone();
    wait_for("stopped", move || !p.is_running()).await;
    let cache = r.cache.clone().unwrap();
    let dir = cache.to_string_lossy().into_owned();
    // Nothing in this process holds the cache any more.
    drop(r.player);
    tokio::time::sleep(Duration::from_millis(200)).await;
    for _ in 0..3 {
        let t = anywhere_mobile::stream_cache_totals(r.session.clone(), dir.clone());
        assert_eq!((t.count, t.bytes), (1, track.len() as u64));
    }
    assert_eq!(cache_files(&cache).len(), 1, "the file is still there");
}

/// Signing out (the gateway closes the player's socket with 1008) deletes the cache, as
/// does the app's clean-up call; "Clear" and "Off" empty it too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_out_clearing_and_off_delete_the_cache() {
    let mut r = cache_rig(true).await;
    let t1 = flac::encode(44_100, 16, &flac::noise(44_100 * 2, 16, 75));
    let t2 = flac::encode(44_100, 16, &flac::noise(44_100 * 2, 16, 76));
    let t3 = flac::encode(44_100, 16, &flac::noise(44_100 * 2, 16, 77));
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(t1));
        s.push_back(StreamPlan::whole(t2));
        s.push_back(StreamPlan::whole(t3));
    }
    r.send(audg_full()).await;
    let cache = r.cache.clone().unwrap();
    let dir = cache.to_string_lossy().into_owned();
    // "Clear".
    play_once(&mut r, 1).await;
    let p = r.player.clone();
    wait_for("kept", move || p.stream_cache_totals().count == 1).await;
    r.player.clear_stream_cache();
    assert_eq!(r.player.stream_cache_totals().count, 0);
    assert!(cache_files(&cache).is_empty());
    // Off.
    play_once(&mut r, 2).await;
    let p = r.player.clone();
    wait_for("kept", move || p.stream_cache_totals().count == 1).await;
    r.player.set_stream_cache_bytes(0);
    let p = r.player.clone();
    wait_for("off", move || p.stream_cache_totals().count == 0).await;
    r.player.set_stream_cache_bytes(GIB);
    // The free functions, for when no player runs, see the same cache.
    play_once(&mut r, 3).await;
    let p = r.player.clone();
    wait_for("kept", move || p.stream_cache_totals().count == 1).await;
    assert_eq!(
        anywhere_mobile::stream_cache_totals(r.session.clone(), dir.clone()).count,
        1
    );
    assert!(anywhere_mobile::clear_stream_cache(r.session.clone(), "relative".into()).is_err());
    // Signing out.
    r.session.logout().await.unwrap();
    let obs = r.obs.clone();
    wait_for("stopped", move || {
        obs.saw(|s| matches!(s.connection, PlayerConnection::Stopped { .. }))
    })
    .await;
    let c = cache.clone();
    wait_for("deleted", move || cache_files(&c).is_empty()).await;
    // A leftover (a crash) is removed by the app's clean-up call, with the folders.
    let scope = cache
        .join("0123456789abcdef0123456789abcdef")
        .join("stream-cache");
    std::fs::create_dir_all(&scope).unwrap();
    std::fs::write(scope.join(format!("{}.bin", "a".repeat(64))), b"x").unwrap();
    anywhere_mobile::remove_stream_spools(dir).unwrap();
    assert!(cache_files(&cache).is_empty());
    assert!(!scope.exists());
}

// ---------------------------------------------------------------------------------------
// Downloaded originals (rolling cache Phase C)
// ---------------------------------------------------------------------------------------

struct QuietDownloads;

impl anywhere_mobile::DownloadObserver for QuietDownloads {
    fn on_downloads(&self, _: anywhere_mobile::DownloadsSnapshot) {}
    fn on_library_changed(&self) {}
}

/// A rig whose player spools, reads a downloads folder and counts what it downloads. No
/// replay cache, so only a download can stand in for the network.
async fn downloads_rig() -> Rig {
    rig_opts(RigOpts {
        spool: true,
        counting: true,
        downloads: Some(true),
        downloads_dir: true,
        ..RigOpts::default()
    })
    .await
}

/// Download library tracks `ids` as originals into the rig's downloads folder, through the
/// gateway, as the app does.
async fn download_originals(r: &Rig, ids: &[i64]) -> Arc<anywhere_mobile::OfflineLibrary> {
    use anywhere_mobile::{DownloadOrigin, DownloadRequest};
    let root = r.downloads.as_ref().unwrap().to_string_lossy().into_owned();
    let lib = anywhere_mobile::OfflineLibrary::open(root, r.session.server().url(), "alice".into())
        .unwrap();
    let dl = anywhere_mobile::Downloader::new(
        r.session.clone(),
        lib.clone(),
        anywhere_mobile::DownloadPolicy::default(),
        anywhere_mobile::NetworkKind::Wifi,
        Arc::new(QuietDownloads),
    )
    .unwrap();
    dl.enqueue(
        ids.iter()
            .map(|id| DownloadRequest {
                track_id: *id,
                album_id: None,
                origin: DownloadOrigin::Manual,
            })
            .collect(),
        anywhere_mobile::FormatChoice::Original,
    );
    let (l, n) = (lib.clone(), ids.len());
    wait_for("the downloads", move || l.tracks().len() == n).await;
    dl.shutdown();
    lib
}

/// Every downloaded file under `root` (any depth).
fn downloaded_files(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "flac") {
                out.push(p);
            }
        }
    }
    out
}

/// A library file: tags and 30 KB of artwork (which the gateway strips from the stream).
fn library_flac(seed: u64, title: &str) -> Vec<u8> {
    let plain = flac::encode(44_100, 16, &flac::noise(44_100 * 3, 16, seed));
    flac::with_tags_and_art(&plain, title, 30_000)
}

fn downloaded_bytes(r: &Rig) -> u64 {
    r.proxy.as_ref().unwrap().down_bytes.load(Ordering::SeqCst)
}

/// An Original FLAC stream of a downloaded album fetches only its first bytes (`?limit=`):
/// the rest comes from the downloads, checked whole first, and the audio is bit-identical.
/// The status and the signal path say so; nothing is kept twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_original_flac_stream_of_a_downloaded_album_plays_from_the_download() {
    let mut r = downloads_rig().await;
    let (t1, t2) = (library_flac(81, "One"), library_flac(82, "Two"));
    assert!(t1.len() > 400_000);
    r.h.lms.add_track(1, "flc", t1.clone());
    r.h.lms.add_track(2, "flc", t2.clone());
    download_originals(&r, &[1, 2]).await;
    let mut want = flac::decode(&t1).1;
    want.extend(flac::decode(&t2).1);
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(t1.clone()));
        s.push_back(StreamPlan::whole(t2.clone()));
    }
    r.send(audg_full()).await;
    let before = downloaded_bytes(&r);
    play_once(&mut r, 1).await;
    play_once(&mut r, 2).await;
    r.stop_pulling();
    let downloaded = downloaded_bytes(&r) - before;
    // Per track, at most the 96 KiB probe, plus the player socket's traffic.
    assert!(
        downloaded < 2 * (96 * 1024 + 16 * 1024),
        "downloaded {downloaded} of {} bytes",
        t1.len() + t2.len()
    );
    assert_bits_equal(&r.pulled.all(), &want, "both tracks from their downloads");
    assert!(r.obs.saw(|s| s.from_downloads), "the status says so");
    assert!(!r.obs.saw(|s| s.from_cache));
    assert!(
        r.obs
            .paths
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .any(|p| p.from_downloads),
        "the signal path says so"
    );
    assert_eq!(r.count("STMd"), 2, "each stream received whole");
    assert_eq!(r.count("HELO"), 1);
    // LMS was never told of bytes it didn't send.
    let told =
        r.h.lms
            .slim_payloads(b"STAT")
            .iter()
            .map(|p| u64::from_be_bytes(p[15..23].try_into().unwrap()))
            .max()
            .unwrap();
    assert!(told <= t2.len() as u64);
    // The downloads are untouched, and no spool is left.
    let files = downloaded_files(r.downloads.as_ref().unwrap());
    assert_eq!(files.len(), 2);
    let mut contents: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
    contents.sort();
    let mut originals = vec![t1, t2];
    originals.sort();
    assert_eq!(contents, originals);
    assert!(spool_files(r.cache.as_ref().unwrap()).is_empty());
    r.player.stop();
}

/// A download changed on the phone (same size) fails its check: the stream carries on from
/// the network, still bit-identical, and the download is left alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_modified_download_falls_back_to_the_network() {
    let mut r = downloads_rig().await;
    let track = library_flac(83, "One");
    r.h.lms.add_track(1, "flc", track.clone());
    download_originals(&r, &[1]).await;
    let file = downloaded_files(r.downloads.as_ref().unwrap())
        .pop()
        .unwrap();
    let mut bytes = std::fs::read(&file).unwrap();
    let at = bytes.len() - 2000;
    bytes[at] ^= 0x21;
    std::fs::write(&file, &bytes).unwrap();
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track.clone()));
    r.send(audg_full()).await;
    let before = downloaded_bytes(&r);
    play_once(&mut r, 1).await;
    r.stop_pulling();
    let downloaded = downloaded_bytes(&r) - before;
    assert!(
        downloaded >= track.len() as u64 - 30_100,
        "from the network: {downloaded}"
    );
    assert_bits_equal(
        &r.pulled.all(),
        &flac::decode(&track).1,
        "the modified download was never played",
    );
    assert!(!r.obs.saw(|s| s.from_downloads));
    assert_eq!(std::fs::read(&file).unwrap(), bytes, "left as it was");
    r.player.stop();
}

/// A different master of the same track (the same tags and length, other audio: another
/// MD5) is not matched: the stream comes from the network.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_different_master_is_not_matched() {
    let mut r = downloads_rig().await;
    let downloaded_master = library_flac(84, "Same title");
    let streamed_master = library_flac(85, "Same title");
    assert_eq!(downloaded_master.len(), streamed_master.len());
    r.h.lms.add_track(1, "flc", downloaded_master);
    download_originals(&r, &[1]).await;
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(streamed_master.clone()));
    r.send(audg_full()).await;
    let before = downloaded_bytes(&r);
    play_once(&mut r, 1).await;
    r.stop_pulling();
    let downloaded = downloaded_bytes(&r) - before;
    assert!(
        downloaded >= streamed_master.len() as u64 - 30_100,
        "from the network: {downloaded}"
    );
    assert_bits_equal(
        &r.pulled.all(),
        &flac::decode(&streamed_master).1,
        "the streamed master, not the downloaded one",
    );
    assert!(!r.obs.saw(|s| s.from_downloads));
    r.player.stop();
}

// ---------------------------------------------------------------------------------------
// Offline controls: the phone's own controls while the server can't be reached
// ---------------------------------------------------------------------------------------

/// What the user does on the phone while the server is away, in [`server_away`].
#[derive(Clone, Copy, PartialEq)]
enum AwayActs {
    /// Nothing: everything is as before (no command for LMS on return).
    Nothing,
    /// Pause, play, pause again: paused on return.
    PauseResumePause,
}

/// A track plays at queue position 2 (LMS's view and the app's agree), then the network
/// goes for a few seconds (within the 120 s grace) while the user does `acts`. Returns the
/// rig and the commands for this player that LMS received after the return.
async fn server_away(acts: AwayActs) -> (Rig, Vec<serde_json::Value>) {
    use anywhere_mobile::LocalRepeat;
    let mut r = rig_opts(RigOpts {
        proxy: true,
        spool: true,
        max_grace_s: Some(120),
        pace: Some(1.0),
        ..RigOpts::default()
    })
    .await;
    let rate = 22_050usize;
    *r.h.lms.status.lock().unwrap() = Some(serde_json::json!({
        "mode": "play", "time": 0, "playlist_cur_index": "2",
        "playlist_loop": [{"playlist index": 2, "id": 1, "duration": 30}]
    }));
    r.player
        .set_queue_snapshot(vec![7, 8, 1, 9], Some(2), LocalRepeat::Off);
    let track = flac::encode(rate as u32, 16, &flac::noise(rate * 30, 16, 91));
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track));
    let mac = r.mac;
    let me = format_mac(&mac);
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMs", 1, 20).await;
    let pulled = r.pulled.clone();
    wait_for("2 s heard", move || pulled.frames() >= rate * 2).await;
    let lms = &r.h.lms;
    wait_for("the track's position", || {
        lms.rpc_calls()
            .iter()
            .any(|p| p[0] == me.as_str() && p[1][0] == "status" && p[1][1] == "-")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    // Online, the phone's own controls are off: LMS decides.
    assert!(r.player.status().offline_controls.is_none());
    assert!(!r.player.local_pause(), "online, LMS's commands are used");
    let calls_before = r.h.lms.rpc_calls().len();
    let proxy = r.proxy.as_ref().unwrap();
    proxy.set_down(true);
    r.player.set_network_available(false);
    let p = r.player.clone();
    wait_for("the phone's controls", move || {
        p.status().offline_controls.is_some_and(|c| c.play_pause)
    })
    .await;
    let c = r.player.status().offline_controls.unwrap();
    assert_eq!((c.index, c.track_id), (Some(2), Some(1)));
    assert!(c.playing && !c.local && !c.waiting_for_server);
    assert!(
        !c.next && !c.previous && !c.seek,
        "nothing else is on the phone"
    );
    assert!(!r.player.local_next(), "greyed out, and refused");
    assert!(!r.player.local_jump(3));
    if acts == AwayActs::PauseResumePause {
        assert!(r.player.local_pause());
        let p = r.player.clone();
        wait_for("paused", move || {
            p.status().playback == LocalPlayback::Paused
        })
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let held_at = r.pulled.frames();
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(r.pulled.frames(), held_at, "silent while paused");
        assert!(
            r.player
                .status()
                .offline_controls
                .is_some_and(|c| !c.playing && c.play_pause)
        );
        assert!(r.player.local_play());
        let pulled = r.pulled.clone();
        wait_for("playing again", move || {
            pulled.frames() > held_at + rate / 4
        })
        .await;
        assert!(r.player.local_pause());
        let p = r.player.clone();
        wait_for("paused again", move || {
            p.status().playback == LocalPlayback::Paused
        })
        .await;
    } else {
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    proxy.set_down(false);
    r.player.set_network_available(true);
    let p = r.player.clone();
    wait_for("back", move || {
        p.status().connection == PlayerConnection::Connected
    })
    .await;
    assert_eq!(r.count("HELO"), 1, "the same session, resumed");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(r.player.status().offline_controls.is_none());
    let sent: Vec<serde_json::Value> = r.h.lms.rpc_calls()[calls_before..]
        .iter()
        .filter(|p| p[0] == me.as_str() && p[1][0] != "status")
        .map(|p| p[1].clone())
        .collect();
    (r, sent)
}

/// With the server away, pause and play work at once on the phone, keeping the position;
/// on its return LMS is told the phone is paused (it never lost the player).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_server_away_pause_and_play_work_on_the_phone() {
    let (r, sent) = server_away(AwayActs::PauseResumePause).await;
    assert_eq!(sent, vec![serde_json::json!(["pause", "1"])], "{sent:?}");
    r.player.stop();
}

/// Regression guard: nothing done on the phone, nothing told to LMS (as before).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_server_away_and_nothing_done_lms_is_told_nothing() {
    let (r, sent) = server_away(AwayActs::Nothing).await;
    assert!(sent.is_empty(), "{sent:?}");
    r.player.stop();
}

/// With the server away, "next" plays the next entry from its download (track 2 is
/// downloaded, track 3 isn't): bit-identical, and it then stops and waits for the server.
/// On its return a new session starts, and LMS is put where the phone is, paused, if its
/// queue still has that track there (`changed`: someone changed it meanwhile). `by_hand`:
/// the user taps next; otherwise the first track ends by itself and the next follows.
async fn skip_to_a_download_with_the_server_away(changed: bool, by_hand: bool) {
    use anywhere_mobile::{LocalAvailability, LocalRepeat};
    let mut r = rig_opts(RigOpts {
        proxy: true,
        spool: true,
        max_grace_s: Some(120),
        pace: Some(1.0),
        downloads: Some(true),
        downloads_dir: true,
        ..RigOpts::default()
    })
    .await;
    let (t1, t2) = (library_flac(91, "One"), library_flac(92, "Two"));
    r.h.lms.add_track(1, "flc", t1.clone());
    r.h.lms.add_track(2, "flc", t2.clone());
    download_originals(&r, &[2]).await;
    assert_eq!(
        r.player.local_availability(vec![1, 2, 3, 0, -1]),
        vec![
            LocalAvailability::None,
            LocalAvailability::Downloaded,
            LocalAvailability::None,
            LocalAvailability::None,
            LocalAvailability::None,
        ]
    );
    *r.h.lms.status.lock().unwrap() = Some(serde_json::json!({
        "mode": "play", "time": 0, "playlist_cur_index": "0",
        "playlist_loop": [{"playlist index": 0, "id": 1, "duration": 3}]
    }));
    r.player
        .set_queue_snapshot(vec![1, 2, 3], Some(0), LocalRepeat::Off);
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(t1.clone()));
    let mac = r.mac;
    let me = format_mac(&mac);
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMs", 1, 20).await;
    let lms = &r.h.lms;
    wait_for("the track's position", || {
        lms.rpc_calls()
            .iter()
            .any(|p| p[0] == me.as_str() && p[1][0] == "status" && p[1][1] == "-")
    })
    .await;
    // The first track whole on the phone (its stream ended cleanly: `DSCO` 0) before the
    // link goes. It usually is within milliseconds of `STMs`, but on a loaded runner the
    // fetch can lag, and a track cut short with the server away can't play to its end.
    r.wait_event("DSCO", 1, 20).await;
    assert_eq!(r.h.lms.slim_payloads(b"DSCO")[0], vec![0], "a clean end");
    let proxy = r.proxy.as_ref().unwrap();
    proxy.set_down(true);
    r.player.set_network_available(false);
    let p = r.player.clone();
    wait_for("next is on the phone", move || {
        p.status().offline_controls.is_some_and(|c| c.next)
    })
    .await;
    let c = r.player.status().offline_controls.unwrap();
    assert!(!c.previous, "the first entry, and not on the phone");
    if by_hand {
        assert!(r.player.local_next());
    }
    let p = r.player.clone();
    wait_for("playing the download", move || {
        let s = p.status();
        s.from_downloads
            && s.playback == LocalPlayback::Playing
            && s.offline_controls
                .is_some_and(|c| c.local && c.index == Some(1) && c.track_id == Some(2))
    })
    .await;
    // Previous from its start goes back to entry 0, which isn't on the phone.
    assert!(!r.player.local_previous());
    // It plays to its end, then waits: entry 2 needs the server.
    let p = r.player.clone();
    for _ in 0..1500 {
        if p.status()
            .offline_controls
            .is_some_and(|c| c.waiting_for_server)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let c = r.player.status().offline_controls.unwrap();
    assert!(c.waiting_for_server && !c.play_pause && !c.next, "{c:?}");
    let want = flac::decode(&t2).1;
    let got = r.pulled.all();
    assert!(got.len() >= want.len());
    assert_bits_equal(
        &got[got.len() - want.len()..],
        &want,
        "the download, whole, last",
    );
    // Back: LMS lost the player meanwhile (a new session), and shows its queue.
    let id_there = if changed { 9 } else { 2 };
    *r.h.lms.status.lock().unwrap() = Some(serde_json::json!({
        "mode": "stop", "playlist_cur_index": "0",
        "playlist_loop": [{"playlist index": 1, "id": id_there}]
    }));
    let calls_before = r.h.lms.rpc_calls().len();
    proxy.set_down(false);
    r.player.set_network_available(true);
    wait_for("a new session's HELO", || r.count("HELO") == 2).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let calls = r.h.lms.rpc_calls()[calls_before..].to_vec();
    let sent: Vec<serde_json::Value> = calls
        .iter()
        .filter(|p| p[0] == me.as_str() && p[1][0] != "status")
        .map(|p| p[1].clone())
        .collect();
    assert!(
        calls
            .iter()
            .any(|p| p[0] == me.as_str()
                && p[1] == serde_json::json!(["status", "1", "1", "tags:x"])),
        "the position was checked with LMS first"
    );
    if changed {
        assert!(sent.is_empty(), "the queue changed: LMS decides ({sent:?})");
    } else {
        assert_eq!(
            sent,
            vec![
                serde_json::json!(["playlist", "index", "1"]),
                serde_json::json!(["pause", "1"]),
            ]
        );
    }
    assert!(r.player.status().offline_controls.is_none());
    r.player.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_server_away_next_plays_a_download_and_lms_follows_on_return() {
    skip_to_a_download_with_the_server_away(false, true).await;
}

/// The track LMS sent ends with the server away: the next entry, downloaded, follows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_server_away_a_track_end_carries_on_into_a_download() {
    skip_to_a_download_with_the_server_away(false, false).await;
}

/// Negative: the queue changed while the server was away: the phone's state is dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_server_away_a_changed_queue_is_left_to_lms() {
    skip_to_a_download_with_the_server_away(true, true).await;
}

/// What happens just before the link goes down, for [`track_end_then_away`].
enum Before {
    /// The track plays out (`STMu`) with LMS in reach and nothing sent to follow it.
    TrackEnds,
    /// As `TrackEnds`, then a long wait: LMS chose to stop there.
    TrackEndsLongAgo,
    /// LMS stops the player (`strm q`).
    LmsStops,
}

/// The track LMS sent ends while LMS is still in reach, then the link goes down.
async fn track_end_then_away(before: Before) {
    use anywhere_mobile::LocalRepeat;
    let mut r = rig_opts(RigOpts {
        proxy: true,
        spool: true,
        max_grace_s: Some(120),
        pace: Some(1.0),
        downloads: Some(true),
        downloads_dir: true,
        ..RigOpts::default()
    })
    .await;
    let (t1, t2) = (library_flac(93, "One"), library_flac(94, "Two"));
    r.h.lms.add_track(1, "flc", t1.clone());
    r.h.lms.add_track(2, "flc", t2.clone());
    download_originals(&r, &[2]).await;
    *r.h.lms.status.lock().unwrap() = Some(serde_json::json!({
        "mode": "play", "time": 0, "playlist_cur_index": "0",
        "playlist_loop": [{"playlist index": 0, "id": 1, "duration": 3}]
    }));
    r.player
        .set_queue_snapshot(vec![1, 2, 3], Some(0), LocalRepeat::Off);
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(t1.clone()));
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMs", 1, 20).await;
    match before {
        Before::TrackEnds => r.wait_event("STMu", 1, 30).await,
        Before::TrackEndsLongAgo => {
            r.wait_event("STMu", 1, 30).await;
            tokio::time::sleep(Duration::from_secs(17)).await;
        }
        Before::LmsStops => {
            tokio::time::sleep(Duration::from_millis(500)).await;
            r.send(strm_frame(b'q', b'0', "")).await;
            // The player's STMf says it has stopped. Waiting for it (rather than a fixed
            // half second) keeps the stop ahead of the link cut on a heavily loaded machine.
            r.wait_event("STMf", 1, 20).await;
        }
    }
    r.proxy.as_ref().unwrap().set_down(true);
    r.player.set_network_available(false);
    let p = r.player.clone();
    wait_for("the controls with the server away", move || {
        p.status().offline_controls.is_some()
    })
    .await;
    if matches!(before, Before::TrackEnds) {
        let p = r.player.clone();
        wait_for("playing the download", move || {
            let s = p.status();
            s.from_downloads
                && s.playback == LocalPlayback::Playing
                && s.offline_controls
                    .is_some_and(|c| c.local && c.index == Some(1) && c.track_id == Some(2))
        })
        .await;
    } else {
        // Nothing starts by itself: LMS had stopped the player.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let s = r.player.status();
        assert!(!s.from_downloads, "{s:?}");
        assert_ne!(s.playback, LocalPlayback::Playing, "{s:?}");
        assert!(
            s.offline_controls.as_ref().is_some_and(|c| !c.local),
            "{s:?}"
        );
    }
    r.player.stop();
}

/// Regression: a track that ended just before the link went down (`STMu` sent, the next
/// track not yet sent) carries on into the next entry when it is downloaded. Before, the
/// phone stopped there because its output was no longer "playing".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_track_ended_just_before_the_server_went_away_carries_on_into_a_download() {
    track_end_then_away(Before::TrackEnds).await;
}

/// Negative: a track that ended long before the link went down was where LMS stopped; the
/// phone doesn't start the next entry by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_track_that_ended_long_before_the_server_went_away_stays_stopped() {
    track_end_then_away(Before::TrackEndsLongAgo).await;
}

/// Negative: LMS stopped the player before the link went down: nothing starts by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_player_lms_stopped_stays_stopped_with_the_server_away() {
    track_end_then_away(Before::LmsStops).await;
}

// --- Reconnect pacing (M11) ----------------------------------------------------------------

/// A fake gateway whose player socket greets and then closes at once (LMS restarting
/// mid-upgrade, or a duplicate player), every time. Its refresh endpoint always signs in.
/// When each player socket was opened.
async fn greet_then_close_gateway() -> (Arc<Mutex<Vec<std::time::Instant>>>, Arc<Server>) {
    use axum::extract::ws::{Message, WebSocketUpgrade};
    use axum::routing::{any, post};

    let opened: Arc<Mutex<Vec<std::time::Instant>>> = Arc::default();
    let o = opened.clone();
    let app = axum::Router::new()
        .route(
            "/v1/auth/refresh",
            post(|| async {
                axum::Json(serde_json::json!({
                    "access_token": "access",
                    "refresh_token": "refresh",
                    "expires_in": 900,
                    "user": {"username": "alice", "role": "listener"},
                    "device": {"id": 1, "name": "Phone", "mac": "02:4c:41:00:00:01"},
                }))
            }),
        )
        .route(
            "/v1/player",
            any(move |ws: WebSocketUpgrade| {
                let o = o.clone();
                async move {
                    o.lock().unwrap().push(std::time::Instant::now());
                    ws.on_upgrade(|mut s| async move {
                        let _ = s.recv().await;
                        let greeting = serde_json::json!({
                            "session": "0123456789abcdef0123456789abcdef",
                            "secret": "fedcba9876543210fedcba9876543210",
                            "mac": "02:4c:41:00:00:01",
                            "name": "Phone",
                            "resumed": false,
                            "grace": 60,
                        });
                        let _ = s.send(Message::Text(greeting.to_string().into())).await;
                        let _ = s.send(Message::Close(None)).await;
                    })
                }
            }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (opened, Server::new(format!("http://{addr}")).unwrap())
}

/// M11 regression: a server that greets and then closes at once is reconnected to with a
/// growing backoff, not every half second for ever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_greets_then_closes_gets_a_growing_backoff() {
    let (opened, server) = greet_then_close_gateway().await;
    let store = MemStore::with(anywhere_mobile::StoredCredentials {
        refresh_token: "refresh-start".into(),
        device_id: 1,
    });
    let session = Session::new(server, store, "Test phone".into()).unwrap();
    let player = LocalPlayer::new(
        session,
        LocalPlayerConfig {
            output: OutputKind::Pull,
            max_sample_rate: 192_000,
            cache_dir: None,
            read_ahead: true,
            stream_cache_bytes: 0,
            downloads_dir: None,
            dsp: DspSettings::default(),
        },
    );
    player.start(Arc::new(Obs::default())).unwrap();
    let o = opened.clone();
    wait_for("connected", move || !o.lock().unwrap().is_empty()).await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    player.stop();
    let at = opened.lock().unwrap().clone();
    let gaps: Vec<Duration> = at.windows(2).map(|w| w[1] - w[0]).collect();
    // About 0.5, 1, 2 and 4 s (±20 %): five or six in 8 s, not sixteen.
    assert!(at.len() <= 7, "{} connections in 8 s: {gaps:?}", at.len());
    assert!(gaps.len() >= 3, "{gaps:?}");
    assert!(
        gaps[2] > gaps[0] && *gaps.last().unwrap() >= Duration::from_millis(1500),
        "the delay grows: {gaps:?}"
    );
}

/// M11 regression: the network flapping (as Android reports during a handover) does not
/// reconnect on every report. Since the live socket outlasts a loss shorter than the
/// settle time, it doesn't reconnect at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn network_flaps_do_not_reconnect_on_every_report() {
    let r = rig_opts(RigOpts {
        proxy: true,
        ..RigOpts::default()
    })
    .await;
    wait_for("connected", || {
        r.player.status().connection == PlayerConnection::Connected
    })
    .await;
    let statuses = r.obs.statuses.lock().unwrap().len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let proxy = r.proxy.as_ref().unwrap();
    let before = proxy.accepted.load(Ordering::SeqCst);
    for _ in 0..20 {
        r.player.set_network_available(false);
        tokio::time::sleep(Duration::from_millis(25)).await;
        r.player.set_network_available(true);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let made = proxy.accepted.load(Ordering::SeqCst) - before;
    assert_eq!(made, 0, "{made} connections for 20 flaps in a second");
    assert_eq!(
        not_connected_since(&r, statuses),
        Vec::<PlayerConnection>::new(),
        "connected throughout"
    );
    assert_eq!(r.player.status().network_flaps, 20);
    r.player.stop();
}

// --- The network coming and going under a live socket (live, 2026-10-15) ----------------

/// The player socket (the first one), once it has been seen.
async fn player_socket(r: &Rig) -> Arc<ConnLog> {
    let proxy = r.proxy.as_ref().unwrap();
    wait_for("the player socket", || !proxy.player_sockets().is_empty()).await;
    proxy.player_sockets()[0].clone()
}

/// Statuses from `from` on that were not `Connected`.
fn not_connected_since(r: &Rig, from: usize) -> Vec<PlayerConnection> {
    r.obs.statuses.lock().unwrap()[from..]
        .iter()
        .map(|s| s.connection.clone())
        .filter(|c| *c != PlayerConnection::Connected)
        .collect()
}

/// Live regression: Android reports the default network lost and back within a moment
/// whenever it picks the default again (Wi-Fi scoring, a validation blip); the engine
/// dropped the working socket at once, by aborting its task, which left the gateway's
/// unread keepalives in the receive buffer, so the kernel reset the connection (the
/// gateway logged "Connection reset without closing handshake" about once a minute). A
/// loss that comes back within the settle time leaves the socket alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_brief_network_flap_leaves_a_live_socket_alone() {
    let mut r = rig_opts(RigOpts {
        record: true,
        pace: Some(1.0),
        ..RigOpts::default()
    })
    .await;
    let track = flac::encode(48_000, 16, &flac::noise(48_000 * 12, 16, 7));
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track));
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    let pulled = r.pulled.clone();
    wait_for("audio", move || pulled.frames() > 48_000).await;
    let socket = player_socket(&r).await;
    let statuses = r.obs.statuses.lock().unwrap().len();

    r.player.set_network_available(false);
    tokio::time::sleep(Duration::from_millis(300)).await;
    r.player.set_network_available(true);
    let heard = r.pulled.frames();
    tokio::time::sleep(Duration::from_secs(3)).await;

    let proxy = r.proxy.as_ref().unwrap();
    assert_eq!(proxy.player_sockets().len(), 1, "no new player socket");
    assert_eq!(socket.end(), None, "the socket is still open");
    assert!(
        !socket.ws_opcodes().contains(&8),
        "no close frame: {:?}",
        socket.ws_opcodes()
    );
    assert_eq!(
        not_connected_since(&r, statuses),
        Vec::<PlayerConnection>::new(),
        "connected throughout"
    );
    assert_eq!(r.player.status().connection, PlayerConnection::Connected);
    assert!(
        r.pulled.frames() > heard + 48_000 * 2,
        "the audio played on"
    );
    assert_eq!(r.count("HELO"), 1);
    assert_eq!(r.h.lms.slim_accepted.load(Ordering::SeqCst), 1);
    assert_eq!(r.player.status().network_flaps, 1, "the flap is counted");
    r.player.stop();
}

/// The network gone for real: once the settle time has passed, the socket is closed with a
/// WebSocket close frame (the gateway sees a clean close, not a reset), nothing is tried
/// while there is no network, and the session resumes when it is back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_real_network_loss_closes_the_socket_cleanly_and_resumes_on_its_return() {
    let r = rig_opts(RigOpts {
        record: true,
        max_grace_s: Some(120),
        ..RigOpts::default()
    })
    .await;
    wait_for("connected", || {
        r.player.status().connection == PlayerConnection::Connected
    })
    .await;
    let socket = player_socket(&r).await;
    let statuses = r.obs.statuses.lock().unwrap().len();

    r.player.set_network_available(false);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        matches!(
            r.player.status().connection,
            PlayerConnection::Reconnecting { .. }
        ),
        "{:?}",
        r.player.status().connection
    );
    let ops = socket.ws_opcodes();
    assert_eq!(ops.last(), Some(&8), "a close frame last: {ops:?}");
    assert_ne!(socket.end(), Some(ClientEnd::Reset), "closed, not reset");
    let proxy = r.proxy.as_ref().unwrap();
    assert_eq!(
        proxy.player_sockets().len(),
        1,
        "nothing tried without a network"
    );

    r.player.set_network_available(true);
    wait_reconnected(&r, statuses, 5).await;
    assert_eq!(proxy.player_sockets().len(), 2);
    assert_eq!(r.count("HELO"), 1, "resumed");
    r.player.stop();
}

/// The app's "reconnect now" (`reconnectNow`) says "gone, back" while the engine is
/// waiting to reconnect: with no socket to keep, the backoff starts again and a connection
/// is tried at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_loss_and_return_while_reconnecting_resets_the_backoff() {
    let r = rig_opts(RigOpts {
        proxy: true,
        ..RigOpts::default()
    })
    .await;
    wait_for("connected", || {
        r.player.status().connection == PlayerConnection::Connected
    })
    .await;
    let proxy = r.proxy.as_ref().unwrap();
    proxy.set_down(true);
    for _ in 0..2_000 {
        if matches!(r.player.status().connection, PlayerConnection::Reconnecting { delay_ms } if delay_ms >= 2_000)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        matches!(r.player.status().connection, PlayerConnection::Reconnecting { delay_ms } if delay_ms >= 2_000),
        "{:?}",
        r.player.status().connection
    );
    let tries = proxy.accepted.load(Ordering::SeqCst);
    let asked = std::time::Instant::now();

    r.player.set_network_available(false);
    r.player.set_network_available(true);

    let a = proxy.accepted.clone();
    wait_for("a try", move || a.load(Ordering::SeqCst) > tries).await;
    assert!(
        asked.elapsed() < Duration::from_millis(1_700),
        "tried at once, not after the backoff: {:?}",
        asked.elapsed()
    );
    // That try fails too (the server is still out of reach): the next follows after the
    // first step of the backoff (at most 0.6 s), not the step it had reached (over 3 s).
    let tried = std::time::Instant::now();
    let a = proxy.accepted.clone();
    wait_for("the next try", move || a.load(Ordering::SeqCst) > tries + 1).await;
    assert!(
        tried.elapsed() < Duration::from_millis(1_200),
        "the backoff started again: the next try came after {:?}",
        tried.elapsed()
    );
    proxy.set_down(false);
    r.player.stop();
}

/// Stopping leaves the gateway cleanly: `BYE!`, then a WebSocket close frame (not a reset).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_sends_bye_then_a_close_frame() {
    let r = rig_opts(RigOpts {
        record: true,
        ..RigOpts::default()
    })
    .await;
    wait_for("connected", || {
        r.player.status().connection == PlayerConnection::Connected
    })
    .await;
    let socket = player_socket(&r).await;
    r.player.stop();
    wait_for("BYE!", || {
        r.h.lms.slim_events().contains(&"BYE!".to_string())
    })
    .await;
    let s = socket.clone();
    wait_for("a close frame", move || s.ws_opcodes().contains(&8)).await;
    let ops = socket.ws_opcodes();
    let bye = ops.iter().rposition(|&o| o == 2).unwrap();
    let close = ops.iter().position(|&o| o == 8).unwrap();
    assert!(bye < close, "BYE! before the close: {ops:?}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_ne!(socket.end(), Some(ClientEnd::Reset), "closed, not reset");
}

/// Signing out: the gateway closes the socket, and the engine answers its close frame
/// before letting go, so the close handshake completes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_out_answers_the_gateways_close_frame() {
    let r = rig_opts(RigOpts {
        record: true,
        ..RigOpts::default()
    })
    .await;
    wait_for("connected", || {
        r.player.status().connection == PlayerConnection::Connected
    })
    .await;
    let socket = player_socket(&r).await;
    r.session.logout().await.unwrap();
    let obs = r.obs.clone();
    wait_for("stopped", move || {
        obs.saw(|s| matches!(s.connection, PlayerConnection::Stopped { .. }))
    })
    .await;
    let s = socket.clone();
    wait_for("a close frame", move || s.ws_opcodes().contains(&8)).await;
    assert_ne!(socket.end(), Some(ClientEnd::Reset), "closed, not reset");
}

// --- Confirming a clean stream end (#12 follow-up) ---------------------------------------
//
// The gateway ends a stream response cleanly only at the true end of the track. A proxy on
// the way (a Cloudflare Tunnel) can pass its deliberate mid-stream end on as a clean one,
// and the player would take it for the end of the track. A clean end that brought bytes is
// confirmed with one more `?offset=` request: empty at the true end, the rest otherwise.

/// The `?offset=` of a stream request target (0 without one).
fn offset_of(target: &str) -> u64 {
    target
        .split_once('?')
        .map(|(_, q)| q)
        .unwrap_or("")
        .split('&')
        .find_map(|kv| kv.strip_prefix("offset="))
        .map_or(0, |v| v.parse().unwrap())
}

async fn stream_rig() -> Rig {
    rig_opts(RigOpts {
        stream_proxy: true,
        ..RigOpts::default()
    })
    .await
}

/// Play `track` to its end (STMu) through the stream proxy, after queueing `acts`.
async fn play_through(r: &mut Rig, track: Vec<u8>, acts: Vec<StreamAct>) {
    r.streams.as_ref().unwrap().then(acts);
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(track));
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 1, 40).await;
    r.stop_pulling();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_true_stream_end_costs_one_empty_confirmation() {
    let mut r = stream_rig().await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100, 16, 91));
    let want = flac::decode(&track).1;
    play_through(&mut r, track, vec![]).await;
    assert_bits_equal(&r.pulled.all(), &want, "the whole track");
    let hits = r.streams.as_ref().unwrap().hits();
    assert_eq!(hits.len(), 2, "{hits:?}");
    let len = hits[0].bytes;
    assert!(len > 0 && hits[0].clean && offset_of(&hits[0].target) == 0);
    assert_eq!(offset_of(&hits[1].target), len, "confirmed from the end");
    assert_eq!(
        (hits[1].status, hits[1].bytes, hits[1].clean),
        (200, 0, true)
    );
    assert_eq!(r.count("STMd"), 1);
    assert_eq!(r.h.lms.stream_requests(), 1);
    r.player.stop();
}

/// Regression (#12 on Android): a proxy ending the response cleanly mid-stream made the
/// player take it for the end of the track and skip the rest.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_early_clean_end_is_confirmed_and_the_rest_fetched() {
    let mut r = stream_rig().await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100 * 2, 16, 92));
    let want = flac::decode(&track).1;
    const CUT: u64 = 128 * 1024;
    assert!(track.len() as u64 > 2 * CUT);
    play_through(&mut r, track, vec![StreamAct::CleanEndAfter(CUT)]).await;
    assert_bits_equal(
        &r.pulled.all(),
        &want,
        "the whole track, past the early end",
    );
    let hits = r.streams.as_ref().unwrap().hits();
    assert_eq!(hits.len(), 3, "{hits:?}");
    assert_eq!((hits[0].bytes, hits[0].clean), (CUT, true), "cut cleanly");
    assert_eq!(offset_of(&hits[1].target), CUT, "confirmed from the cut");
    assert!(hits[1].bytes > CUT && hits[1].clean, "the rest followed");
    let len = CUT + hits[1].bytes;
    assert_eq!(
        offset_of(&hits[2].target),
        len,
        "then confirmed at the true end"
    );
    assert_eq!((hits[2].status, hits[2].bytes), (200, 0));
    assert_eq!(r.count("STMd"), 1);
    assert_eq!(
        r.h.lms.stream_requests(),
        1,
        "the gateway resumed its upstream"
    );
    r.player.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_confirmation_ends_the_track_as_before() {
    let mut r = stream_rig().await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100, 16, 93));
    let want = flac::decode(&track).1;
    let t = std::time::Instant::now();
    play_through(&mut r, track, vec![StreamAct::Pass, StreamAct::Refuse(404)]).await;
    assert_bits_equal(&r.pulled.all(), &want, "the whole track");
    let hits = r.streams.as_ref().unwrap().hits();
    assert_eq!(hits.len(), 2, "refused: never asked again {hits:?}");
    assert_eq!(offset_of(&hits[1].target), hits[0].bytes);
    assert_eq!(hits[1].status, 404);
    assert!(t.elapsed() < Duration::from_secs(20), "no hanging on to it");
    assert_eq!(r.count("STMd"), 1);
    assert_eq!(r.count("STMn"), 0, "not a failed track");
    r.player.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failing_confirmation_gives_up_after_a_few_retries() {
    let mut r = stream_rig().await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100, 16, 94));
    let want = flac::decode(&track).1;
    let mut acts = vec![StreamAct::Pass];
    for _ in 0..5 {
        acts.push(StreamAct::Drop);
        acts.push(StreamAct::Refuse(503));
    }
    play_through(&mut r, track, acts).await;
    assert_bits_equal(&r.pulled.all(), &want, "the whole track");
    // Nothing more is asked once it gave up.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let hits = r.streams.as_ref().unwrap().hits();
    // The download, the confirmation and its 3 retries (protocol::CONFIRM_RETRIES).
    assert_eq!(hits.len(), 1 + 1 + 3, "{hits:?}");
    let end = hits[0].bytes;
    assert!(
        hits[1..]
            .iter()
            .all(|h| offset_of(&h.target) == end && h.bytes == 0)
    );
    assert!(hits.iter().any(|h| h.status == 503) && hits.iter().any(|h| h.status == 0));
    assert_eq!(r.count("STMd"), 1);
    assert_eq!(r.count("STMn"), 0, "not a failed track");
    r.player.stop();
}

/// Robustness: a confirmation answered with more bytes than the track has (a hostile or
/// broken server) is fed and confirmed in turn; the gateway then refuses an offset past
/// what it has (416), which ends it. Nothing panics, nothing loops, and the player plays
/// the next track.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_confirmation_bringing_extra_bytes_never_panics_or_loops() {
    let mut r = stream_rig().await;
    let track = flac::encode(44_100, 16, &flac::noise(44_100, 16, 95));
    let junk: Vec<u8> = (0..3000u32).map(|i| (i * 37 % 251) as u8).collect();
    r.streams
        .as_ref()
        .unwrap()
        .then([StreamAct::Pass, StreamAct::Reply(junk.clone())]);
    let next = flac::encode(44_100, 16, &flac::noise(22_050, 16, 96));
    let want_next = flac::decode(&next).1;
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan::whole(track));
        s.push_back(StreamPlan::whole(next));
    }
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    let streams = r.streams.as_ref().unwrap();
    wait_for("the third request", || streams.hits().len() >= 3).await;
    let hits = streams.hits();
    let len = hits[0].bytes;
    assert_eq!(offset_of(&hits[1].target), len);
    assert_eq!(hits[1].bytes, junk.len() as u64);
    assert_eq!(offset_of(&hits[2].target), len + junk.len() as u64);
    assert_eq!(
        hits[2].status, 416,
        "the gateway refuses an offset past its end"
    );
    // The engine is still alive: the next track plays to its end.
    tokio::time::sleep(Duration::from_secs(1)).await;
    // The first track ended as one does (its extra bytes undecodable after its end).
    r.wait_event("STMu", 1, 40).await;
    assert_eq!(r.count("STMd"), 1);
    let before = r.pulled.all().len();
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 2, 40).await;
    r.stop_pulling();
    let all = r.pulled.all();
    assert!(all.len() >= before + want_next.len());
    assert_bits_equal(
        &all[all.len() - want_next.len()..],
        &want_next,
        "the next track",
    );
    let streams = r.streams.as_ref().unwrap();
    assert_eq!(streams.hits().len(), 3 + 2, "{:?}", streams.hits());
    r.player.stop();
}

/// Robustness: a response that ends cleanly with nothing at all is the end at once (no
/// confirmation, which would have nothing to go on), and the player carries on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clean_end_with_no_bytes_ends_at_once() {
    let mut r = stream_rig().await;
    r.streams
        .as_ref()
        .unwrap()
        .then([StreamAct::Reply(Vec::new())]);
    let next = flac::encode(44_100, 16, &flac::noise(22_050, 16, 97));
    let want_next = flac::decode(&next).1;
    r.h.lms
        .streams
        .lock()
        .unwrap()
        .push_back(StreamPlan::whole(next));
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;
    let streams = r.streams.as_ref().unwrap();
    wait_for("the request", || !streams.hits().is_empty()).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let streams = r.streams.as_ref().unwrap();
    assert_eq!(streams.hits().len(), 1, "never asked again");
    // Nothing to decode: the core says so, as it always has.
    assert_eq!(r.count("STMn"), 1, "{:?}", r.h.lms.slim_events());
    r.send(strm_s(b'f', &mac)).await;
    r.wait_event("STMu", 1, 40).await;
    r.stop_pulling();
    assert_bits_equal(&r.pulled.all(), &want_next, "the next track");
    let streams = r.streams.as_ref().unwrap();
    assert_eq!(streams.hits().len(), 3, "{:?}", streams.hits());
    r.player.stop();
}

// --- The gateway's stream message, end to end (protocol 2) ------------------------------

/// The real gateway's stream message reaches the signal path of the stream it describes:
/// a FLAC 24/96 passed through shows LMS's stream (read from its STREAMINFO) and the
/// gateway's pass-through, and the badge "Hi-Res · FLAC 24/96"; a seek (`strm q`, then a
/// headerless `strm s`) brings the new stream's own facts (no STREAMINFO: rate and depth
/// unknown) for the new track, never the old one's, and the badge stays Hi-Res from the
/// decoder; a resume leaves the snapshot as it was, and the message the gateway re-sends
/// after the greeting is not counted as a frame (the next resume asks for the same count).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_real_gateways_stream_message_reaches_the_signal_path() {
    use anywhere_mobile::{
        DiagramBlockKind, QualityFile, QualityNetwork, QualityOrigin, StreamQuality, StreamSent,
        StreamServed,
    };
    let mut r = rig_opts(RigOpts {
        record: true,
        pace: Some(1.0),
        ..RigOpts::default()
    })
    .await;
    let track = flac::encode_self_describing(96_000, 24, &flac::noise(96_000 * 8, 24, 11));
    // The seek's stream: the same frames without `fLaC` and STREAMINFO (42 bytes), as LMS
    // sends a FLAC from a seek point.
    assert_eq!(&track[..4], b"fLaC");
    let headerless = track[42..].to_vec();
    let (gate1, gate2) = (
        Arc::new(tokio::sync::Notify::new()),
        Arc::new(tokio::sync::Notify::new()),
    );
    {
        let mut s = r.h.lms.streams.lock().unwrap();
        s.push_back(StreamPlan {
            body: track,
            gate_at: Some((1024 * 1024, gate1.clone())),
        });
        s.push_back(StreamPlan {
            body: headerless,
            gate_at: Some((1024 * 1024, gate2.clone())),
        });
    }
    let file = QualityFile {
        kind: Some("flc".into()),
        rate: Some(96_000),
        bits: Some(24),
        kbps: None,
        channels: Some(2),
    };
    let origin = QualityOrigin::Setting {
        network: Some(QualityNetwork::Wifi),
        level: StreamQuality::Original,
    };
    let mac = r.mac;
    r.send(audg_full()).await;
    r.send(strm_s(b'f', &mac)).await;

    // 1. The stream as LMS served it and as the gateway sent it.
    let full = StreamServed {
        codec: "flac".into(),
        rate: Some(96_000),
        bits: Some(24),
        channels: Some(2),
        gain_db: None,
    };
    let obs = r.obs.clone();
    let want = full.clone();
    wait_for("the stream message in the signal path", move || {
        obs.last_path().is_some_and(|p| {
            p.source_rate == 96_000
                && p.served.as_ref() == Some(&want)
                && p.sent == Some(StreamSent::Passthrough)
        })
    })
    .await;
    let d = r
        .player
        .quality_diagram(Some(file.clone()), Some(origin), true);
    assert_eq!(d.badge.as_ref().unwrap().text, "Hi-Res \u{b7} FLAC 24/96");
    let gateway = d
        .blocks
        .iter()
        .find(|b| b.kind == DiagramBlockKind::Gateway)
        .unwrap();
    assert_eq!(gateway.note, "Passed through unchanged");
    assert_eq!(gateway.format, "FLAC 24/96");
    assert!(d.blocks.iter().all(|b| !b.lowers));

    // 2. A seek: the headerless stream's own message (no STREAMINFO), for the new track.
    let before_seek = r.obs.paths.lock().unwrap().len();
    r.send(strm_frame(b'q', b'f', "")).await;
    r.send(strm_s(b'f', &mac)).await;
    let obs = r.obs.clone();
    wait_for("the seek's message in the signal path", move || {
        obs.last_path().is_some_and(|p| {
            p.served
                .as_ref()
                .is_some_and(|s| s.codec == "flac" && s.rate.is_none() && s.bits.is_none())
        })
    })
    .await;
    let paths = r.obs.paths.lock().unwrap().clone();
    assert!(
        paths[..before_seek]
            .iter()
            .flatten()
            .all(|p| p.served.as_ref().is_none_or(|s| s.rate == Some(96_000))),
        "the seek's facts never showed for the first stream"
    );
    let seeked = r.obs.last_path().unwrap();
    assert_eq!(seeked.sent, Some(StreamSent::Passthrough));
    assert_eq!(seeked.source_rate, 96_000, "decoded from the frames");
    // The decoder says what the headerless stream is: Hi-Res still, and no LMS block.
    let d = r
        .player
        .quality_diagram(Some(file.clone()), Some(origin), true);
    assert_eq!(d.badge.as_ref().unwrap().text, "Hi-Res \u{b7} FLAC 24/96");
    assert!(
        !d.blocks.iter().any(|b| b.kind == DiagramBlockKind::Lms),
        "{:?}",
        d.blocks
    );

    // 3. A resume: the snapshot is unchanged, and the message re-sent after the greeting is
    // not a frame.
    let snapshot = (seeked.served.clone(), seeked.sent);
    let statuses = r.obs.statuses.lock().unwrap().len();
    r.proxy.as_ref().unwrap().cut_all();
    wait_reconnected(&r, statuses, 20).await;
    // Long enough for the re-sent message (and anything else) to be read.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let p = r.obs.last_path().unwrap();
    assert_eq!(
        (p.served.clone(), p.sent),
        snapshot,
        "unchanged by the resume"
    );
    let statuses = r.obs.statuses.lock().unwrap().len();
    r.proxy.as_ref().unwrap().cut_all();
    wait_reconnected(&r, statuses, 20).await;
    let forms: Vec<serde_json::Value> = r
        .proxy
        .as_ref()
        .unwrap()
        .player_sockets()
        .iter()
        .map(|c| serde_json::from_str(&c.ws_texts()[0]).unwrap())
        .collect();
    assert_eq!(forms.len(), 3, "{forms:?}");
    let received = |f: &serde_json::Value| f["resume"]["received"].as_u64().unwrap();
    assert!(received(&forms[1]) > 0, "{forms:?}");
    // Nothing binary came from LMS between the two resumes: the count stands still.
    assert_eq!(
        received(&forms[2]),
        received(&forms[1]),
        "a text message was counted as a frame: {forms:?}"
    );
    assert_eq!(r.count("HELO"), 1, "resumed, not a new session");
    let p = r.obs.last_path().unwrap();
    assert_eq!((p.served.clone(), p.sent), snapshot);
    gate1.notify_one();
    gate2.notify_one();
    r.stop_pulling();
    r.player.stop();
}
