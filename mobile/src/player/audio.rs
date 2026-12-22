//! The audio half of the engine, shared by both playback sources (plan §3.2, SPEC D14):
//! the LMS stream (the core's Slimproto player) and the local queue of downloaded files.
//!
//! ```text
//!   AudioSource (LMS stream | local files) ─► pipeline (DSP, levelling, resampler)
//!                                              ─► ring ─► output (AAudio callback)
//!                                    negotiation (bit-perfect USB) ┘   signal path ┘
//! ```
//!
//! Everything from decoded PCM to the device lives here once, so DSP, levelling, the
//! bit-perfect route, gapless playback across tracks of the same format and the signal path
//! behave identically whichever source feeds it.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anywhere_core::decode::SourceFormat;
use anywhere_core::dsp::levelling::Measurement;
use anywhere_core::player::{OutputCorrection, Player, TrackAudio};

use super::OutputRoute;
use super::SignalPathInfo;
use super::clock::{self, Presentation};
use super::negotiate::{
    self, MixerOffer, NotBitPerfect, OutputNegotiator, OutputOffers, PcmEncoding, Plan, RouteState,
    SourceSpec,
};
use super::output::{AudioOutput, OutputEvent};
use super::pipeline::{DspSettings, Pipeline};
use super::protocol;
use super::ring::{CHANNELS, Producer, Ring};
use super::signal;
use super::transitions::{TrackFacts, TrackFactsSource, Transitions};
use super::visual::{VisualShared, VisualTap};
use crate::error::ApiError;

/// Audio queued in the ring ahead of the output. Enough to ride out a slow tick, small
/// enough that pause and skip feel immediate (pause also holds the ring at once).
pub(crate) const RING_AHEAD: Duration = Duration::from_millis(400);
/// Frames pulled from the source per block.
const BLOCK_FRAMES: usize = 4096;
/// Retry opening a failed output this often.
const OUTPUT_RETRY: Duration = Duration::from_secs(2);
/// Rates tried when the output can't take the source's (the engine then resamples).
const FALLBACK_RATES: [u32; 2] = [48_000, 44_100];

/// The output plays silence this long before it rests (see [`AudioPath::rest`]): long enough
/// for what the device still holds to be heard, over Bluetooth too, and for the gap between
/// two tracks to pass without closing it.
const REST_AFTER_NS: i64 = 500_000_000;
/// A timed start on an output just opened again waits this long for the device to say when
/// its frames are heard; then what is handed over is taken as heard at once.
const CLOCK_WAIT_NS: i64 = 600_000_000;

/// A timed start asked for while the output rested (see [`AudioPath::settle_start`]).
struct LateStart {
    /// When the first frame should be heard (monotonic ns).
    target_ns: i64,
    /// When it was asked for.
    since_ns: i64,
    /// The ring has the device frame to start at.
    armed: bool,
}

/// Where decoded PCM comes from. Both sources hand over interleaved stereo `f32` in
/// segments, one per track, numbered by a sequence (`seq`), never crossing a track boundary
/// in one pull, so per-track processing (levelling) and the output format can follow.
pub(crate) trait AudioSource {
    /// The audio the next pull returns (the first segment not yet fully pulled).
    fn next_audio(&self) -> Option<TrackAudio>;
    /// Fill `out` with up to `out.len() / 2` frames of one track; `None` if nothing.
    fn pull_track(&mut self, out: &mut [f32]) -> Option<(u32, usize)>;
    /// Format details of a track still queued.
    fn track_audio(&self, seq: u32) -> Option<TrackAudio>;
    /// The track audible now.
    fn playing_track(&self) -> Option<u32>;
    /// Nothing more to pull until another track starts.
    fn audio_exhausted(&self) -> bool;
    /// The volume applied to pulled samples (unity: untouched).
    fn applied_volume(&self) -> (f32, f32);
    /// Ignore any volume (a bit-perfect route: the DAC's volume rules).
    fn set_fixed_volume(&mut self, fixed: bool);
}

impl AudioSource for Player {
    fn next_audio(&self) -> Option<TrackAudio> {
        Player::next_audio(self)
    }

    fn pull_track(&mut self, out: &mut [f32]) -> Option<(u32, usize)> {
        Player::pull_track(self, out)
    }

    fn track_audio(&self, seq: u32) -> Option<TrackAudio> {
        Player::track_audio(self, seq)
    }

    fn playing_track(&self) -> Option<u32> {
        Player::playing_track(self)
    }

    fn audio_exhausted(&self) -> bool {
        Player::audio_exhausted(self)
    }

    fn applied_volume(&self) -> (f32, f32) {
        Player::applied_volume(self)
    }

    fn set_fixed_volume(&mut self, fixed: bool) {
        Player::set_fixed_volume(self, fixed);
    }
}

/// What the app-facing player object shares with the engine thread about the output.
pub(crate) struct OutputShared {
    pub ring: Arc<Ring>,
    /// The app asked for silence now (becoming noisy, focus loss).
    pub hold: AtomicBool,
    pub route: Mutex<OutputRoute>,
    /// Bit-perfect output negotiation (the host's `AudioManager`), if any.
    pub negotiator: Mutex<Option<Arc<dyn OutputNegotiator>>>,
    /// The visualiser: whether the app wants frames, and the newest one due.
    pub visual: Arc<VisualShared>,
}

/// The pipeline, ring producer, output and its negotiated route.
pub(crate) struct AudioPath {
    pub out: Arc<OutputShared>,
    pub producer: Producer,
    output: Box<dyn AudioOutput>,
    output_failed_at: Option<Instant>,
    device: String,
    pub pipeline: Pipeline,
    block: Vec<f32>,
    /// How the open output was set up.
    pub route_state: RouteState,
    /// The stream format of the open output.
    out_encoding: PcmEncoding,
    /// The mixer attributes the host applied for us (cleared when the output closes).
    applied: Option<(MixerOffer, Arc<dyn OutputNegotiator>)>,
    /// What the device offered at the last negotiation (to tell whether a new track
    /// needs another format).
    last_offers: Option<OutputOffers>,
    /// The source of the audio the output was opened for.
    current_source: Option<SourceFormat>,
    /// The track whose output format was last checked.
    planned_seq: Option<u32>,
    /// Negotiate again at the next poll.
    pub renegotiate: bool,
    /// The signal path may have changed: publish it.
    signal_dirty: bool,
    /// Why the output last failed to open (taken by the engine for its status).
    error: Option<String>,
    /// Crossfades between tracks (off by default: then nothing passes through it).
    pub transitions: Transitions,
    /// The ring position last reported as heard (positions only move forward).
    heard_pos: u64,
    /// The visualiser's analysis (nothing while the app hasn't asked for it).
    visual: VisualTap,
    /// How what is heard is known at the output (the device's timestamp or an estimate),
    /// with its latency and errors, for the status.
    meter: clock::OutputMeter,
    /// Since when the output has played nothing but silence (monotonic ns).
    quiet_since: Option<i64>,
    /// The output is closed because nothing plays; it opens again for the next audio.
    resting: bool,
    /// Reopening failed with audio still queued: the source's rate, to try again at.
    reopen_rate: Option<u32>,
    late_start: Option<LateStart>,
}

/// What the transitions ask about tracks, from the engine's lookups and the pipeline.
struct FactsFrom<'a> {
    dsp: &'a DspSettings,
    analysis: &'a dyn Fn(u32) -> Option<Measurement>,
    facts: &'a dyn Fn(u32) -> Option<TrackFacts>,
}

impl TrackFactsSource for FactsFrom<'_> {
    fn facts(&self, seq: u32) -> Option<TrackFacts> {
        (self.facts)(seq)
    }

    fn level_db(&self, seq: u32, audio: Option<&TrackAudio>) -> f64 {
        if !self.dsp.active() {
            return 0.0;
        }
        let tags = audio.and_then(|a| a.source).map(|s| s.replay_gain);
        super::pipeline::levelling_decision(self.dsp, tags.as_ref(), (self.analysis)(seq)).0
    }
}

impl AudioPath {
    pub(crate) fn new(
        out: Arc<OutputShared>,
        output: Box<dyn AudioOutput>,
        dsp: DspSettings,
    ) -> Result<AudioPath, ApiError> {
        let transitions = dsp_transitions(&dsp);
        let producer = out
            .ring
            .producer()
            .ok_or_else(|| ApiError::invalid("player already running"))?;
        Ok(AudioPath {
            out,
            producer,
            output,
            output_failed_at: None,
            device: String::new(),
            pipeline: Pipeline::new(dsp),
            block: vec![0.0; BLOCK_FRAMES * CHANNELS],
            route_state: RouteState::default(),
            out_encoding: PcmEncoding::Float,
            applied: None,
            last_offers: None,
            current_source: None,
            planned_seq: None,
            renegotiate: false,
            signal_dirty: false,
            error: None,
            transitions: Transitions::new(transitions),
            heard_pos: 0,
            visual: VisualTap::default(),
            meter: clock::OutputMeter::default(),
            quiet_since: None,
            resting: false,
            reopen_rate: None,
            late_start: None,
        })
    }

    /// Let the output rest while nothing plays, and wake it for the next audio. Called at the
    /// end of each tick, once the ring's hold says whether anything is to be heard.
    ///
    /// Paused, the ring hands the device silence. A device left open so keeps Android's mixer,
    /// the CPU and the Bluetooth link busy for as long as the pause lasts, and tells a headset
    /// that music still plays, so its button sends "pause" again instead of "play" (#81). So
    /// after [`REST_AFTER_NS`] of silence the output is closed. What is queued stays in the
    /// ring and carries on through the new stream, at the same rate and in the same format.
    ///
    /// `soon`: a track is loading, so audio follows. The output stays open (or opens) for it:
    /// a synced group's start is then placed on a device clock that already runs, and nothing
    /// of the track's beginning is lost to opening the device.
    pub(crate) fn rest(&mut self, now_ns: i64, soon: bool, src: Option<&mut dyn AudioSource>) {
        let ring = &self.out.ring;
        if soon || !ring.is_held() || ring.start_pending() || self.late_start.is_some() {
            self.quiet_since = None;
            if self.resting {
                self.wake(src);
            } else if let Some(rate) = self.reopen_rate {
                // No device took it last time. What is queued waits for one (`fill` opens the
                // output only for new audio, once the old has played out).
                let source = self.current_source;
                match src {
                    Some(s) => self.open_output(rate, source, s),
                    None => self.open_output(rate, source, &mut NoSource),
                };
            }
            self.settle_start(now_ns);
            return;
        }
        if self.resting || !self.meter.is_open() || !self.output.rests() {
            return;
        }
        let since = *self.quiet_since.get_or_insert(now_ns);
        if now_ns.saturating_sub(since) >= REST_AFTER_NS {
            self.output.close();
            self.meter.closed();
            self.resting = true;
        }
    }

    /// Open the output again as it was. If that fails (the device changed meanwhile), set it
    /// up afresh.
    fn wake(&mut self, src: Option<&mut dyn AudioSource>) {
        self.resting = false;
        let Some(rate) = self.pipeline.out_rate() else {
            return; // nothing set up any more: the next audio opens it
        };
        let ring = self.out.ring.clone();
        match self.output.open(&ring, rate, self.out_encoding) {
            Ok(o) => {
                self.device = o.device;
                self.meter.opened();
            }
            Err(_) => self.reopen_output(src),
        }
    }

    /// A timed start asked for while the output rested: once the reopened device says when its
    /// frames are heard, place the start on its clock. By then the time may have passed: the
    /// ring drops what should have been heard since, so a synced player still joins in step.
    fn settle_start(&mut self, now_ns: i64) {
        let Some(s) = self.late_start.as_mut() else {
            return;
        };
        let ring = &self.out.ring;
        if !ring.is_held() || (s.armed && !ring.start_pending()) {
            // Started, or something else let the audio go: there is nothing left to place.
            self.cancel_start();
            return;
        }
        if s.armed {
            return;
        }
        let Some(rate) = self.pipeline.out_rate() else {
            self.late_start = None;
            return;
        };
        let given_up = now_ns.saturating_sub(s.since_ns) >= CLOCK_WAIT_NS;
        let frame = match self.output.presentation() {
            Presentation::At(ts) if ts.usable(now_ns) => clock::frame_for(ts, rate, s.target_ns),
            Presentation::At(_) | Presentation::Unavailable if !given_up => return,
            _ => handed_over_frame(ring, rate, now_ns, s.target_ns),
        };
        ring.start_at(frame.max(0) as u64);
        s.armed = true;
    }

    /// A timed start waits for the output to wake: the ring releases its hold itself.
    pub(crate) fn waking(&self) -> bool {
        self.late_start.is_some()
    }

    /// Forget a timed start that has not happened yet (the hold stays as it is).
    pub(crate) fn cancel_start(&mut self) {
        self.late_start = None;
        self.out.ring.cancel_start();
    }

    /// With the output resting nothing reads the ring, so nothing would apply what was just
    /// dropped from it and give the space back: do it here.
    fn settle_ring(&self) {
        if self.resting
            && let Some(mut consumer) = self.out.ring.consumer()
        {
            consumer.read(&mut []);
        }
    }

    /// How the output's position is known now, for the status.
    pub(crate) fn output_clock(&self) -> clock::OutputClockReport {
        self.meter.report()
    }

    /// The signal path may have changed since the last call.
    pub(crate) fn take_signal_dirty(&mut self) -> bool {
        std::mem::take(&mut self.signal_dirty)
    }

    /// Why the output last failed to open, once.
    pub(crate) fn take_error(&mut self) -> Option<String> {
        self.error.take()
    }

    /// A new source (a new LMS session): track numbers start again.
    pub(crate) fn forget_plan(&mut self) {
        self.planned_seq = None;
    }

    /// Source frames that have become audible since the last call.
    pub(crate) fn played(&mut self) -> u64 {
        self.played_at(clock::mono_ns())
    }

    /// Source frames that have become audible since the last call, as of monotonic time
    /// `now_ns`: what the output has presented by then (from its timestamp), not just what
    /// it has been handed. Without a usable timestamp, what it has been handed less the
    /// device's buffer.
    pub(crate) fn played_at(&mut self, now_ns: i64) -> u64 {
        let dev = self.heard_frame(now_ns);
        let ring = &self.out.ring;
        let pos = ring.presented_pos(dev).max(self.heard_pos);
        self.heard_pos = pos;
        let played = self.pipeline.played(pos);
        self.visual.heard(&self.out.visual, played);
        played
    }

    /// The device frame being heard at `now_ns` (and, on the way, the output clock's
    /// latency and errors for the status).
    fn heard_frame(&mut self, now_ns: i64) -> u64 {
        let written = self.out.ring.device_frames();
        let Some(rate) = self.pipeline.out_rate() else {
            return written;
        };
        let pres = self.output.presentation();
        let buffer = self.output.buffer_frames();
        self.meter.heard(now_ns, rate, written, pres, buffer)
    }

    /// Apply one of LMS's sync corrections at the output: `host_ns` converts the core's
    /// host time (ms) to monotonic ns. Returns true if a timed start was armed (the ring then
    /// releases itself at the right frame; until then the engine must leave the hold alone).
    pub(crate) fn apply_correction(
        &mut self,
        c: OutputCorrection,
        now_ns: i64,
        host_ns: impl Fn(u64) -> i64,
    ) -> bool {
        let ring = &self.out.ring;
        let Some(rate) = self.pipeline.out_rate() else {
            return false; // no output yet: the core's own timing applies
        };
        let frames = |ms: u32| u64::from(ms) * u64::from(rate) / 1000;
        match c {
            OutputCorrection::Pause { ms } => ring.insert_silence(frames(ms)),
            OutputCorrection::Skip { ms } => ring.skip(frames(ms)),
            OutputCorrection::StartAt { at_ms } => {
                let target_ns = host_ns(at_ms);
                if self.resting {
                    // The device has no clock yet: placed once it is awake (`settle_start`).
                    ring.set_hold(true);
                    self.late_start = Some(LateStart {
                        target_ns,
                        since_ns: now_ns,
                        armed: false,
                    });
                    return true;
                }
                self.late_start = None;
                let target = match self.output.timestamp() {
                    Some(ts) if ts.usable(now_ns) => clock::frame_for(ts, rate, target_ns),
                    // No timestamp yet: assume what is handed over is heard at once.
                    _ => handed_over_frame(ring, rate, now_ns, target_ns),
                };
                ring.start_at(target.max(0) as u64);
                return true;
            }
        }
        false
    }

    /// Drop audio queued between the source and the speaker (a flush, a skip, a seek).
    pub(crate) fn drop_queued_audio(&mut self) {
        self.cancel_start();
        self.reopen_rate = None; // nothing queued any more: `fill` opens it for what follows
        self.producer.discard_all();
        self.settle_ring();
        self.pipeline.reset();
        self.transitions.reset();
        self.visual.flush();
    }

    /// A partial flush (`strm f`, see [`anywhere_core::player::QueueTrim`]): drop the audio
    /// held of any track after `keep` (in the transitions, the pipeline and the ring), and
    /// keep the rest, so the audible track plays on and the dropped one is never heard.
    pub(crate) fn trim_after(&mut self, keep: u32) {
        self.transitions.trim_after(keep);
        if let Some(at) = self.pipeline.trim_after(keep) {
            self.producer.discard_from(at);
            self.settle_ring();
        }
        if self.planned_seq.is_some_and(|s| s > keep) {
            self.planned_seq = None;
        }
    }

    /// Nothing waits between the source and the ring (no pending block, nothing held).
    pub(crate) fn idle(&self) -> bool {
        !self.pipeline.has_pending() && self.transitions.is_empty()
    }

    /// Close the output for good (stopping): Android's normal mixing is restored.
    pub(crate) fn close_output(&mut self, src: Option<&mut dyn AudioSource>) {
        self.output.close();
        self.meter.closed();
        self.awake();
        self.late_start = None;
        self.reopen_rate = None;
        self.clear_mixer_attributes();
        self.route_state = RouteState::default();
        self.out_encoding = PcmEncoding::Float;
        if let Some(p) = src {
            p.set_fixed_volume(false);
        }
    }

    /// The output was closed or opened by something else than [`AudioPath::rest`]: it is not
    /// resting, and any silence is counted from now.
    fn awake(&mut self) {
        self.resting = false;
        self.quiet_since = None;
    }

    /// Restore Android's normal mixing, through the negotiator that set the attributes
    /// (even if the host has since replaced or removed it).
    fn clear_mixer_attributes(&mut self) {
        if let Some((_, n)) = self.applied.take() {
            n.apply(None);
        }
    }

    fn negotiator(&self) -> Option<Arc<dyn OutputNegotiator>> {
        self.out.negotiator.lock().ok().and_then(|n| n.clone())
    }

    /// React to the output's events and to renegotiation requests.
    pub(crate) fn poll_output(&mut self, src: Option<&mut dyn AudioSource>) {
        if let Some(OutputEvent::Disconnected) = self.output.poll_event() {
            // Headphones unplugged, Bluetooth gone: reopen on the new default device.
            self.reopen_output(src);
        } else if self.renegotiate {
            // A USB DAC came or went, or the bit-perfect setting changed: set the output
            // up again now (queued audio carries on through the new stream).
            self.renegotiate = false;
            self.last_offers = None;
            self.reopen_output(src);
        }
    }

    /// Move audio from the source through the pipeline into the ring, reopening the output
    /// when the source's rate or format changes. `gate`: hold back new audio (a fresh start
    /// waiting for its loudness analysis). `analysis`: a track's R128 measurement, if known.
    /// `facts`: what transitions need to know about a track (album, analysis), if known.
    pub(crate) fn fill(
        &mut self,
        src: &mut dyn AudioSource,
        gate: bool,
        analysis: &dyn Fn(u32) -> Option<Measurement>,
        facts: &dyn Fn(u32) -> Option<TrackFacts>,
    ) {
        let ring = self.out.ring.clone();
        let wanted = dsp_transitions(self.pipeline.dsp());
        if wanted != self.transitions.config() {
            self.transitions.set_config(wanted);
            self.signal_dirty = true;
        }
        let through = self.transitions.active();
        loop {
            if !self.pipeline.write_pending(&mut self.producer) {
                return; // the ring is full
            }
            if through && self.output_failed_at.is_none() {
                // Keep the end of the current track in hand, for the next boundary.
                self.transitions.top_up(src, &mut self.block);
            }
            let next = if through {
                self.transitions.next_audio(src)
            } else {
                src.next_audio()
            };
            let Some(next) = next else {
                let exhausted = if through {
                    self.transitions.exhausted(src)
                } else {
                    src.audio_exhausted()
                };
                if exhausted && self.pipeline.is_resampling() {
                    // The end of the audio: let the resampler's last frames out.
                    self.pipeline.drain_resampler();
                    continue;
                }
                return;
            };
            let rate = next.sample_rate;
            // A new track at the same rate may still need another output format (e.g. a
            // 24-bit track after a 16-bit one on a bit-perfect DAC).
            let new_format = self.planned_seq != Some(next.seq)
                && needs_new_format(&self.last_offers, self.out_encoding, &next);
            if self.planned_seq != Some(next.seq) && !new_format {
                self.planned_seq = Some(next.seq);
            }
            if self.pipeline.src_rate() != Some(rate) || new_format {
                if self.pipeline.src_rate().is_some() && self.pipeline.is_resampling() {
                    self.pipeline.drain_resampler();
                    if !self.pipeline.write_pending(&mut self.producer) {
                        return;
                    }
                }
                // Play out everything at the old rate first (a rate change is a track
                // boundary), then reopen the output at the new one.
                if !ring.is_empty() {
                    return;
                }
                if !self.open_output(rate, next.source, src) {
                    return;
                }
                self.planned_seq = Some(next.seq);
                continue;
            }
            if self.output_failed_at.is_some() {
                return;
            }
            let ahead = (u64::from(self.pipeline.out_rate().unwrap_or(rate))
                * RING_AHEAD.as_millis() as u64
                / 1000) as usize
                * CHANNELS;
            let ahead = ahead.min(ring.capacity() / 2);
            if ring.len() >= ahead {
                return;
            }
            if gate {
                return;
            }
            let (seq, frames, src_frames) = if through {
                let info = FactsFrom {
                    dsp: self.pipeline.dsp(),
                    analysis,
                    facts,
                };
                let low = ring.len() < ahead / 2;
                let Some(p) = self.transitions.pull(src, &mut self.block, &info, low) else {
                    return;
                };
                (p.seq, p.frames, p.src_frames)
            } else {
                let Some((seq, frames)) = src.pull_track(&mut self.block) else {
                    return;
                };
                (seq, frames, frames as u64)
            };
            let source = src.track_audio(seq).and_then(|t| t.source);
            let tags = source.map(|s| s.replay_gain);
            let block = &self.block[..frames * CHANNELS];
            // Loudness compensation follows the volume the source applied to this block.
            let (l, r) = src.applied_volume();
            self.pipeline.set_volume(f64::from(l.max(r)));
            self.pipeline.push_counted(
                block,
                seq,
                tags.as_ref(),
                analysis(seq),
                source_bits(source),
                src_frames,
            );
            // The visualiser sees the decoded audio (before our DSP), on this thread.
            let block_rate = self.pipeline.src_rate().unwrap_or(rate);
            self.visual
                .pushed(&self.out.visual, block, seq, block_rate, src_frames);
        }
    }

    /// Open the output for audio at `rate` from `source`; false if it failed (retried
    /// later).
    ///
    /// With a negotiator (a USB DAC on Android 14+), the bit-perfect format is negotiated
    /// first and the stream opened in it at the source's rate; if anything refuses, Android's
    /// normal mixer is restored and the output opens as float, as without one: at the
    /// source's rate, or a fallback rate with our resampler.
    fn open_output(
        &mut self,
        rate: u32,
        source: Option<SourceFormat>,
        src: &mut dyn AudioSource,
    ) -> bool {
        if let Some(t) = self.output_failed_at
            && t.elapsed() < OUTPUT_RETRY
        {
            return false;
        }
        self.output.close();
        self.meter.closed();
        self.awake();
        self.current_source = source;
        let spec = SourceSpec {
            rate,
            bits: source_bits(source),
        };
        let negotiator = self.negotiator();
        let (mut plan, dac) = match &negotiator {
            Some(n) => {
                let offers = n.offers();
                let device = protocol::clean_name(&offers.device);
                let plan = negotiate::plan(spec, &offers);
                self.last_offers = Some(offers);
                (plan, device)
            }
            None => {
                self.last_offers = None;
                (Plan::mixed(NotBitPerfect::NoUsbDac), String::new())
            }
        };
        // Apply the mixer attributes (or restore normal mixing). A negotiator that was
        // replaced clears what it set first.
        if let Some((_, old)) = &self.applied
            && !negotiator.as_ref().is_some_and(|n| Arc::ptr_eq(n, old))
        {
            self.clear_mixer_attributes();
        }
        match (plan.offer, &negotiator) {
            (Some(offer), Some(n)) => {
                if n.apply(Some(offer)) {
                    self.applied = Some((offer, n.clone()));
                } else {
                    self.applied = None;
                    plan = Plan::mixed(NotBitPerfect::NotApplied);
                }
            }
            _ => self.clear_mixer_attributes(),
        }
        let ring = self.out.ring.clone();
        if plan.encoding != PcmEncoding::Float {
            match self.output.open(&ring, rate, plan.encoding) {
                Ok(o) if o.rate == rate && o.encoding == plan.encoding => {
                    // A bit-perfect route: the DAC's volume rules, so no loudness.
                    self.pipeline.set_direct(true);
                    if self.pipeline.configure(rate, rate).is_ok() {
                        self.output_ready(o.device, o.encoding, plan.quantise_bits);
                        self.route_state = RouteState {
                            direct: true,
                            encoding: o.encoding,
                            device: dac,
                            reasons: plan.reasons,
                        };
                        src.set_fixed_volume(true);
                        self.signal_dirty = true;
                        return true;
                    }
                    self.output.close();
                }
                Ok(_) => self.output.close(),
                Err(_) => {}
            }
            // The stream wouldn't take the negotiated format: back to normal mixing.
            self.clear_mixer_attributes();
            plan = Plan::mixed(NotBitPerfect::FormatRefused);
        }
        let mut last_err = String::new();
        let candidates =
            std::iter::once(rate).chain(FALLBACK_RATES.into_iter().filter(|r| *r != rate));
        for try_rate in candidates {
            self.pipeline.set_direct(false);
            match self.output.open(&ring, try_rate, PcmEncoding::Float) {
                Ok(o) => match self.pipeline.configure(rate, o.rate) {
                    Ok(()) => {
                        self.output_ready(o.device, o.encoding, None);
                        self.route_state = RouteState {
                            direct: false,
                            encoding: PcmEncoding::Float,
                            device: dac,
                            reasons: plan.reasons,
                        };
                        src.set_fixed_volume(false);
                        self.signal_dirty = true;
                        return true;
                    }
                    Err(e) => {
                        self.output.close();
                        last_err = e;
                    }
                },
                Err(e) => last_err = e,
            }
        }
        self.pipeline.unconfigure();
        self.output_failed_at = Some(Instant::now());
        self.error = Some(protocol::clean_name(&last_err));
        false
    }

    fn output_ready(&mut self, device: String, encoding: PcmEncoding, bits: Option<u32>) {
        self.device = device;
        self.reopen_rate = None;
        self.out_encoding = encoding;
        self.pipeline.set_output_bits(bits);
        self.output_failed_at = None;
        self.meter.opened();
    }

    fn reopen_output(&mut self, src: Option<&mut dyn AudioSource>) {
        let Some(src_rate) = self.pipeline.src_rate() else {
            return;
        };
        self.try_reopen(src_rate, src);
        if !self.meter.is_open() {
            self.reopen_rate = Some(src_rate);
        }
    }

    fn try_reopen(&mut self, src_rate: u32, src: Option<&mut dyn AudioSource>) {
        self.output.close();
        self.meter.closed();
        self.awake();
        self.output_failed_at = None;
        self.signal_dirty = true;
        if self.negotiator().is_some() || self.route_state.direct {
            // The device may offer something else now (a DAC came or went): negotiate
            // afresh. Queued audio carries on through the new stream.
            match src {
                Some(s) => {
                    self.open_output(src_rate, self.current_source, s);
                }
                None => {
                    let mut none = NoSource;
                    self.open_output(src_rate, self.current_source, &mut none);
                }
            }
            return;
        }
        let ring = self.out.ring.clone();
        let out = self.pipeline.out_rate().unwrap_or(src_rate);
        match self.output.open(&ring, out, PcmEncoding::Float) {
            Ok(o) => {
                self.device = o.device;
                self.meter.opened();
            }
            Err(_) => {
                // The new device can't take that rate: start over (fallbacks, resampling).
                self.pipeline.unconfigure();
                let source = self.current_source;
                match src {
                    Some(s) => {
                        self.open_output(src_rate, source, s);
                    }
                    None => {
                        self.open_output(src_rate, source, &mut NoSource);
                    }
                }
            }
        }
    }

    /// The signal path for what `src` is playing now (`None` while nothing is audible).
    pub(crate) fn signal_path(&self, src: &dyn AudioSource) -> Option<SignalPathInfo> {
        let route = self.out.route.lock().map(|r| r.clone()).unwrap_or_default();
        let seq = src.playing_track()?;
        let audio = src.track_audio(seq)?;
        let out_rate = self.pipeline.out_rate()?;
        Some(signal::describe(&signal::Inputs {
            transitions: self.transitions.config().describe(),
            audio,
            volume: src.applied_volume(),
            pipeline_stages: self.pipeline.stages(),
            dsp_active: self.pipeline.processing(),
            dsp_chain: self.pipeline.dsp_processing(),
            duck: self.out.ring.gain(),
            out_rate,
            device: if route.device.is_empty() {
                self.device.clone()
            } else {
                route.device.clone()
            },
            mixer_rate: route.mixer_rate,
            route: self.route_state.clone(),
        }))
    }
}

/// The device frame heard at `target_ns` if what is handed over is heard at once (the output
/// can't say, or not yet).
fn handed_over_frame(ring: &Ring, rate: u32, now_ns: i64, target_ns: i64) -> i64 {
    let ahead = (i128::from(target_ns) - i128::from(now_ns)) * i128::from(rate) / 1_000_000_000;
    (i128::from(ring.device_frames()) + ahead).clamp(0, i128::from(i64::MAX)) as i64
}

/// A stand-in source when the output must be reopened with no source at hand.
struct NoSource;

impl AudioSource for NoSource {
    fn next_audio(&self) -> Option<TrackAudio> {
        None
    }

    fn pull_track(&mut self, _: &mut [f32]) -> Option<(u32, usize)> {
        None
    }

    fn track_audio(&self, _: u32) -> Option<TrackAudio> {
        None
    }

    fn playing_track(&self) -> Option<u32> {
        None
    }

    fn audio_exhausted(&self) -> bool {
        true
    }

    fn applied_volume(&self) -> (f32, f32) {
        (1.0, 1.0)
    }

    fn set_fixed_volume(&mut self, _: bool) {}
}

/// Would `next` need another stream format than the open output's (`current`)? Judged
/// from what the device offered at the last negotiation; never without a negotiator.
fn needs_new_format(
    offers: &Option<OutputOffers>,
    current: PcmEncoding,
    next: &TrackAudio,
) -> bool {
    let Some(offers) = offers else {
        return false;
    };
    let spec = SourceSpec {
        rate: next.sample_rate,
        bits: source_bits(next.source),
    };
    negotiate::plan(spec, offers).encoding != current
}

/// The integer depth of a lossless source (`None`: lossy, float or not yet known).
pub(crate) fn source_bits(source: Option<SourceFormat>) -> Option<u32> {
    source.filter(|s| s.lossless).and_then(|s| s.bits)
}

/// The transition settings carried in the DSP settings.
pub(crate) fn dsp_transitions(dsp: &DspSettings) -> super::transitions::TransitionConfig {
    super::transitions::TransitionConfig {
        mode: dsp.transitions,
        fade_s: dsp.crossfade_s,
    }
    .sanitised()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::player::clock::{OutputClock, Timestamp};
    use crate::player::ring::Consumer;

    /// What the fake output reports, and the ring's consumer it took (the "device").
    #[derive(Default)]
    struct FakeState {
        presentation: Option<Presentation>,
        buffer: Option<u64>,
        consumer: Option<Consumer>,
        /// Every open so far, and how many of the next ones fail.
        opens: Vec<(u32, PcmEncoding)>,
        fail_opens: u32,
        /// A host that pulls PCM itself: never rests.
        host: bool,
        /// The device has just gone (headphones unplugged).
        gone: bool,
    }

    impl FakeState {
        fn is_open(&self) -> bool {
            self.consumer.is_some()
        }
    }

    /// A test double for an output device: opens at any rate, reports whatever timestamp
    /// and buffer the test sets, and lets the test play frames through it.
    struct FakeOutput(Arc<Mutex<FakeState>>);

    impl AudioOutput for FakeOutput {
        fn open(
            &mut self,
            ring: &Arc<Ring>,
            rate: u32,
            encoding: PcmEncoding,
        ) -> Result<super::super::output::Opened, String> {
            let mut s = self.0.lock().unwrap();
            s.consumer = None;
            if s.fail_opens > 0 {
                s.fail_opens -= 1;
                return Err("no such device".into());
            }
            s.opens.push((rate, encoding));
            s.consumer = Some(ring.consumer().ok_or("in use")?);
            ring.reset_device_clock();
            Ok(super::super::output::Opened {
                rate,
                encoding,
                device: "Fake".into(),
            })
        }

        fn close(&mut self) {
            self.0.lock().unwrap().consumer = None;
        }

        fn poll_event(&mut self) -> Option<OutputEvent> {
            std::mem::take(&mut self.0.lock().unwrap().gone).then_some(OutputEvent::Disconnected)
        }

        fn timestamp(&self) -> Option<Timestamp> {
            match self.0.lock().unwrap().presentation {
                Some(Presentation::At(ts)) => Some(ts),
                _ => None,
            }
        }

        fn presentation(&self) -> Presentation {
            self.0
                .lock()
                .unwrap()
                .presentation
                .unwrap_or(Presentation::Unsupported)
        }

        fn buffer_frames(&self) -> Option<u64> {
            self.0.lock().unwrap().buffer
        }

        fn rests(&self) -> bool {
            !self.0.lock().unwrap().host
        }
    }

    const RATE: u32 = 48_000;

    /// An audio path on the fake output, open at 48 kHz, with a second of audio queued.
    fn path_with_audio() -> (AudioPath, Arc<Mutex<FakeState>>) {
        let ring = Ring::new(1 << 18);
        let out = Arc::new(OutputShared {
            ring: ring.clone(),
            hold: AtomicBool::new(false),
            route: Mutex::new(OutputRoute::default()),
            negotiator: Mutex::new(None),
            visual: Arc::new(VisualShared::default()),
        });
        let state = Arc::new(Mutex::new(FakeState::default()));
        let mut path = AudioPath::new(
            out,
            Box::new(FakeOutput(state.clone())),
            DspSettings::default(),
        )
        .unwrap();
        assert!(path.open_output(RATE, None, &mut NoSource));
        let block = vec![0.25f32; RATE as usize * CHANNELS];
        path.pipeline
            .push_counted(&block, 0, None, None, None, u64::from(RATE));
        assert!(path.pipeline.write_pending(&mut path.producer));
        ring.set_hold(false);
        (path, state)
    }

    /// The device takes `frames` frames from the ring.
    fn play(state: &Arc<Mutex<FakeState>>, frames: usize) {
        let mut buf = vec![0f32; frames * CHANNELS];
        state
            .lock()
            .unwrap()
            .consumer
            .as_mut()
            .unwrap()
            .read(&mut buf);
    }

    /// No usable timestamp and a 4800-frame device buffer at 48 kHz: what is reported as
    /// heard is 100 ms less than what was handed over, and it never goes backwards.
    #[test]
    fn without_a_timestamp_the_device_buffer_is_taken_off() {
        let (mut path, state) = path_with_audio();
        state.lock().unwrap().buffer = Some(4800);
        state.lock().unwrap().presentation = Some(Presentation::Unavailable);
        play(&state, 24_000);
        let now = clock::mono_ns();
        assert_eq!(path.out.ring.device_frames(), 24_000);
        let mut heard = path.played_at(now);
        assert_eq!(heard, 24_000 - 4800, "100 ms less than written");
        let report = path.output_clock();
        assert_eq!(report.clock, Some(OutputClock::Estimated));
        assert_eq!(report.latency_ms, 100);
        // The buffer grows (AAudio may enlarge it): what was heard stays heard.
        state.lock().unwrap().buffer = Some(9600);
        play(&state, 960);
        heard += path.played_at(now + 20_000_000);
        assert_eq!(heard, 24_000 - 4800);
        // And carries on as more is played.
        for i in 0..20 {
            play(&state, 960);
            heard += path.played_at(now + (i + 2) * 20_000_000);
            assert!(heard >= 24_000 - 4800);
        }
        assert_eq!(heard, 24_000 + 21 * 960 - 9600);
    }

    /// With a usable timestamp, what is heard comes from it, and the latency is measured.
    #[test]
    fn with_a_timestamp_the_device_clock_is_used() {
        let (mut path, state) = path_with_audio();
        state.lock().unwrap().buffer = Some(4800);
        play(&state, 24_000);
        let now = clock::mono_ns();
        state.lock().unwrap().presentation = Some(Presentation::At(Timestamp {
            frame: 24_000 - 1920,
            at_ns: now,
        }));
        assert_eq!(path.played_at(now), 24_000 - 1920);
        let report = path.output_clock();
        assert_eq!(report.clock, Some(OutputClock::Device));
        assert_eq!(report.latency_ms, 40);
        assert_eq!(report.errors_per_min, 0);
    }

    /// Closing the output: no clock to report.
    #[test]
    fn a_closed_output_has_no_clock() {
        let (mut path, state) = path_with_audio();
        play(&state, 4800);
        path.played_at(clock::mono_ns());
        assert!(path.output_clock().clock.is_some());
        path.close_output(None);
        assert_eq!(path.output_clock().clock, None);
    }

    const MS: i64 = 1_000_000;

    /// What the device hears next: `frames` frames of the left channel.
    fn hear(state: &Arc<Mutex<FakeState>>, frames: usize) -> Vec<f32> {
        let mut buf = vec![0f32; frames * CHANNELS];
        let mut s = state.lock().unwrap();
        s.consumer.as_mut().unwrap().read(&mut buf);
        buf.chunks(CHANNELS).map(|f| f[0]).collect()
    }

    /// A path whose audio counts up (each frame's value is its number / 2^17), so a test can
    /// tell which frame is heard; paused after `heard` frames.
    fn counted_and_paused(heard: usize) -> (AudioPath, Arc<Mutex<FakeState>>) {
        let (mut path, state) = path_with_audio();
        path.drop_queued_audio();
        let block: Vec<f32> = (0..RATE)
            .flat_map(|i| [i as f32 / 131_072.0; CHANNELS])
            .collect();
        path.pipeline
            .push_counted(&block, 1, None, None, None, u64::from(RATE));
        assert!(path.pipeline.write_pending(&mut path.producer));
        let got = hear(&state, heard);
        assert_eq!(frame_no(*got.last().unwrap()), heard as u32 - 1);
        path.out.ring.set_hold(true);
        (path, state)
    }

    fn frame_no(v: f32) -> u32 {
        (v * 131_072.0).round() as u32
    }

    /// Ticks (every 20 ms) from `from` to `to`, ms.
    fn ticks(path: &mut AudioPath, from: i64, to: i64) {
        let mut t = from;
        while t <= to {
            path.rest(t * MS, false, None);
            t += 20;
        }
    }

    /// Regression (#81): paused, the output kept playing silence. Android then kept the
    /// Bluetooth link streaming, and a headset that goes by that sent "pause" again when its
    /// button was pressed to resume. Paused for a moment it is closed, and resuming carries
    /// on with the very next frame.
    #[test]
    fn a_paused_output_rests_and_resumes_at_the_next_frame() {
        let (mut path, state) = counted_and_paused(9_600);
        ticks(&mut path, 0, 480);
        assert!(
            state.lock().unwrap().is_open(),
            "what it holds is still heard"
        );
        ticks(&mut path, 500, 520);
        assert!(!state.lock().unwrap().is_open(), "closed while paused");
        assert_eq!(path.output_clock().clock, None);
        ticks(&mut path, 540, 60_000);
        assert_eq!(state.lock().unwrap().opens.len(), 1, "and it stays closed");
        // Resume.
        path.out.ring.set_hold(false);
        path.rest(60_020 * MS, false, None);
        assert_eq!(
            state.lock().unwrap().opens,
            vec![(RATE, PcmEncoding::Float); 2],
            "opened again as it was"
        );
        let got = hear(&state, 480);
        assert_eq!(frame_no(got[0]), 9_600, "nothing lost, nothing repeated");
        assert_eq!(frame_no(got[479]), 10_079);
        // What was heard is still counted once.
        assert_eq!(path.played(), 10_080);
        assert_eq!(path.played(), 0);
    }

    /// A pause shorter than that, and the gap between two tracks, leave the output alone.
    #[test]
    fn a_short_silence_does_not_close_the_output() {
        let (mut path, state) = counted_and_paused(9_600);
        for round in 0..10 {
            let from = round * 1_000;
            path.out.ring.set_hold(true);
            ticks(&mut path, from, from + 480);
            path.out.ring.set_hold(false);
            ticks(&mut path, from + 500, from + 980);
        }
        assert!(state.lock().unwrap().is_open());
        assert_eq!(state.lock().unwrap().opens.len(), 1);
    }

    /// A track is loading: the output stays open, and one that rests opens for it, however
    /// long it takes (a synced group waits for its slowest player).
    #[test]
    fn the_output_is_open_while_a_track_loads() {
        let (mut path, state) = counted_and_paused(9_600);
        for t in 0..200 {
            path.rest(t * 20 * MS, true, None);
        }
        assert_eq!(state.lock().unwrap().opens.len(), 1);
        assert!(state.lock().unwrap().is_open());
        ticks(&mut path, 4_000, 4_600);
        assert!(!state.lock().unwrap().is_open());
        path.rest(4_620 * MS, true, None);
        assert!(state.lock().unwrap().is_open(), "opened before the start");
        assert!(path.out.ring.is_held(), "still silent");
    }

    /// A host that pulls PCM itself keeps its output: it would take a closed one for the end.
    #[test]
    fn a_pulling_hosts_output_never_rests() {
        let (mut path, state) = counted_and_paused(9_600);
        state.lock().unwrap().host = true;
        ticks(&mut path, 0, 60_000);
        assert!(state.lock().unwrap().is_open());
        assert_eq!(state.lock().unwrap().opens.len(), 1);
    }

    /// Seeking again and again while paused: nothing reads the ring, yet each seek gives the
    /// space of the audio it drops back, and what is heard on resuming is the last one's.
    #[test]
    fn seeks_while_resting_do_not_fill_the_ring() {
        let (mut path, state) = counted_and_paused(9_600);
        ticks(&mut path, 0, 600);
        assert!(!state.lock().unwrap().is_open());
        for seek in 1..=40u32 {
            path.drop_queued_audio();
            assert!(path.out.ring.is_empty(), "seek {seek}");
            let block = vec![seek as f32 / 64.0; RATE as usize * CHANNELS];
            path.pipeline
                .push_counted(&block, 1 + seek, None, None, None, u64::from(RATE));
            assert!(
                path.pipeline.write_pending(&mut path.producer),
                "seek {seek}: the ring is full"
            );
        }
        path.out.ring.set_hold(false);
        path.rest(700 * MS, false, None);
        assert_eq!(hear(&state, 4)[0], 40.0 / 64.0);
    }

    /// The next track dropped while resting (`strm f`): the current one is kept, whole.
    #[test]
    fn a_partial_flush_while_resting_keeps_the_current_track() {
        let (mut path, state) = counted_and_paused(9_600);
        let next = vec![0.9f32; 4_800 * CHANNELS];
        path.pipeline
            .push_counted(&next, 2, None, None, None, 4_800);
        assert!(path.pipeline.write_pending(&mut path.producer));
        ticks(&mut path, 0, 600);
        path.trim_after(1);
        assert_eq!(path.out.ring.len(), (RATE as usize - 9_600) * CHANNELS);
        path.out.ring.set_hold(false);
        path.rest(700 * MS, false, None);
        let got = hear(&state, RATE as usize - 9_600 + 100);
        assert_eq!(frame_no(got[0]), 9_600);
        assert_eq!(frame_no(got[RATE as usize - 9_601]), RATE - 1);
        assert!(got[RATE as usize - 9_600..].iter().all(|v| *v == 0.0));
    }

    /// The device went away during the pause (Bluetooth off): waking falls back to setting
    /// the output up afresh, and the audio queued carries on there.
    #[test]
    fn waking_on_another_device_sets_the_output_up_afresh() {
        let (mut path, state) = counted_and_paused(9_600);
        ticks(&mut path, 0, 600);
        state.lock().unwrap().fail_opens = 1;
        path.out.ring.set_hold(false);
        path.rest(700 * MS, false, None);
        assert!(state.lock().unwrap().is_open());
        assert_eq!(frame_no(hear(&state, 4)[0]), 9_600);
    }

    /// The time between two tries to open a failed output has passed.
    fn retry_is_due(path: &mut AudioPath) {
        let at = path.output_failed_at.expect("the output failed");
        path.output_failed_at = at.checked_sub(OUTPUT_RETRY);
    }

    /// No device takes the audio on waking (a call has them all): the error is reported, and
    /// once one does the queued audio plays on by itself. It used to stay silent for good:
    /// the next try waited for the queue to play out, with nothing to play it.
    #[test]
    fn waking_with_no_device_plays_on_when_one_is_back() {
        let (mut path, state) = counted_and_paused(9_600);
        ticks(&mut path, 0, 600);
        state.lock().unwrap().fail_opens = u32::MAX;
        path.out.ring.set_hold(false);
        ticks(&mut path, 700, 900);
        assert!(!state.lock().unwrap().is_open());
        assert!(path.take_error().is_some());
        let tries = u32::MAX - state.lock().unwrap().fail_opens;
        ticks(&mut path, 920, 1_200);
        let more = u32::MAX - state.lock().unwrap().fail_opens;
        assert_eq!(tries, more, "not tried on every tick");
        // Paused meanwhile: nothing is opened for silence.
        path.out.ring.set_hold(true);
        retry_is_due(&mut path);
        ticks(&mut path, 1_220, 1_400);
        assert_eq!(u32::MAX - state.lock().unwrap().fail_opens, more);
        path.out.ring.set_hold(false);
        path.rest(1_420 * MS, false, None);
        assert!(u32::MAX - state.lock().unwrap().fail_opens > more);
        // A device again.
        state.lock().unwrap().fail_opens = 0;
        retry_is_due(&mut path);
        path.rest(4_000 * MS, false, None);
        assert_eq!(frame_no(hear(&state, 4)[0]), 9_600, "nothing lost");
    }

    /// The same for a device that goes while playing, with no other to take over at once.
    #[test]
    fn a_lost_device_plays_on_when_another_is_there() {
        let (mut path, state) = counted_and_paused(9_600);
        path.out.ring.set_hold(false);
        state.lock().unwrap().gone = true;
        state.lock().unwrap().fail_opens = u32::MAX;
        path.poll_output(None);
        path.rest(0, false, None);
        assert!(!state.lock().unwrap().is_open());
        state.lock().unwrap().fail_opens = 0;
        retry_is_due(&mut path);
        path.rest(2_000 * MS, false, None);
        assert_eq!(frame_no(hear(&state, 4)[0]), 9_600);
    }

    /// A DAC change during the pause sets the output up again, then it rests again.
    #[test]
    fn renegotiating_while_resting_rests_again() {
        let (mut path, state) = counted_and_paused(9_600);
        ticks(&mut path, 0, 600);
        path.renegotiate = true;
        path.poll_output(None);
        assert!(state.lock().unwrap().is_open());
        ticks(&mut path, 620, 1_200);
        assert!(!state.lock().unwrap().is_open());
        path.out.ring.set_hold(false);
        path.rest(1_220 * MS, false, None);
        assert_eq!(frame_no(hear(&state, 4)[0]), 9_600);
    }

    /// A synced group resumes at an exact time, on a player whose output rests: the device
    /// opens at once, its clock says when frames are heard, and the start is placed on it.
    #[test]
    fn a_timed_start_waits_for_the_woken_devices_clock() {
        let (mut path, state) = counted_and_paused(9_600);
        ticks(&mut path, 0, 600);
        state.lock().unwrap().presentation = Some(Presentation::Unavailable);
        // At 1000 ms: start at 1200 ms.
        let start = OutputCorrection::StartAt { at_ms: 1_200 };
        assert!(path.apply_correction(start, 1_000 * MS, |ms| ms as i64 * MS));
        path.rest(1_000 * MS, false, None);
        assert!(state.lock().unwrap().is_open());
        assert!(path.waking() && path.out.ring.is_held());
        // Silence while the device starts: 40 ms handed over.
        assert!(hear(&state, 1_920).iter().all(|v| *v == 0.0));
        path.rest(1_040 * MS, false, None);
        assert!(!path.out.ring.start_pending(), "no clock yet");
        // The device now says frame 960 is heard at 1060 ms, so 1200 ms is frame 7680.
        state.lock().unwrap().presentation = Some(Presentation::At(Timestamp {
            frame: 960,
            at_ns: 1_060 * MS,
        }));
        path.rest(1_060 * MS, false, None);
        assert!(path.out.ring.start_pending());
        let got = hear(&state, 7_680);
        let first = got.iter().position(|v| *v != 0.0).unwrap();
        assert_eq!(1_920 + first, 7_680, "to the frame");
        assert_eq!(frame_no(got[first]), 9_600);
        path.rest(1_080 * MS, false, None);
        assert!(!path.waking());
    }

    /// The clock comes only after the start's time: what should have been heard since is
    /// dropped, so the player is in step from its first frame.
    #[test]
    fn a_timed_start_missed_while_waking_joins_in_step() {
        let (mut path, state) = counted_and_paused(9_600);
        ticks(&mut path, 0, 600);
        state.lock().unwrap().presentation = Some(Presentation::Unavailable);
        let start = OutputCorrection::StartAt { at_ms: 1_050 };
        assert!(path.apply_correction(start, 1_000 * MS, |ms| ms as i64 * MS));
        path.rest(1_000 * MS, false, None);
        hear(&state, 4_800);
        // Frame 4800 is heard at 1100 ms: the start was due 50 ms (2400 frames) before it.
        state.lock().unwrap().presentation = Some(Presentation::At(Timestamp {
            frame: 4_800,
            at_ns: 1_100 * MS,
        }));
        path.rest(1_100 * MS, false, None);
        let got = hear(&state, 480);
        assert_eq!(frame_no(got[0]), 9_600 + 2_400);
        path.rest(1_120 * MS, false, None);
        assert!(!path.waking());
    }

    /// A device that never says when its frames are heard: the start is not held for ever.
    #[test]
    fn a_timed_start_does_not_wait_for_ever_for_a_clock() {
        for pres in [
            Some(Presentation::Unavailable),
            None, // no timestamps at all: nothing to wait for
        ] {
            let (mut path, state) = counted_and_paused(9_600);
            ticks(&mut path, 0, 600);
            state.lock().unwrap().presentation = pres;
            let start = OutputCorrection::StartAt { at_ms: 1_100 };
            assert!(path.apply_correction(start, 1_000 * MS, |ms| ms as i64 * MS));
            let mut heard = None;
            for t in 0..60 {
                path.rest((1_000 + t * 20) * MS, false, None);
                if hear(&state, 960).iter().any(|v| *v != 0.0) {
                    heard = Some(t * 20);
                    break;
                }
            }
            let at = heard.expect("it starts");
            assert!(at <= 640, "{pres:?}: {at} ms");
            path.rest(3_000 * MS, false, None);
            assert!(!path.waking());
        }
    }

    /// Paused again before the timed start: it is forgotten, and the output rests again.
    #[test]
    fn a_timed_start_cancelled_while_waking_leaves_nothing_behind() {
        let (mut path, state) = counted_and_paused(9_600);
        ticks(&mut path, 0, 600);
        state.lock().unwrap().presentation = Some(Presentation::Unavailable);
        let start = OutputCorrection::StartAt { at_ms: 1_200 };
        assert!(path.apply_correction(start, 1_000 * MS, |ms| ms as i64 * MS));
        path.rest(1_000 * MS, false, None);
        path.cancel_start();
        assert!(!path.waking());
        ticks(&mut path, 1_020, 1_600);
        assert!(!state.lock().unwrap().is_open());
        path.out.ring.set_hold(false);
        path.rest(1_620 * MS, false, None);
        assert_eq!(frame_no(hear(&state, 4)[0]), 9_600);
    }

    /// The hold is let go by something else (playing on with the server away) while a start
    /// waits: the audio plays, and the start does not keep the output from resting later.
    #[test]
    fn a_released_hold_ends_a_waiting_start() {
        let (mut path, state) = counted_and_paused(9_600);
        ticks(&mut path, 0, 600);
        state.lock().unwrap().presentation = Some(Presentation::Unavailable);
        let start = OutputCorrection::StartAt { at_ms: 1_200 };
        assert!(path.apply_correction(start, 1_000 * MS, |ms| ms as i64 * MS));
        path.out.ring.set_hold(false);
        path.rest(1_000 * MS, false, None);
        assert!(!path.waking());
        assert_eq!(frame_no(hear(&state, 4)[0]), 9_600);
        path.out.ring.set_hold(true);
        ticks(&mut path, 1_020, 1_600);
        assert!(!state.lock().unwrap().is_open());
    }

    /// Any order of pausing, resuming, seeking, loading, timed starts, device changes and
    /// failures: no panic, and once playing with a device there, audio is heard.
    #[test]
    fn random_rests_and_wakes_always_play_in_the_end() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for round in 0..200 {
            let (mut path, state) = counted_and_paused(960);
            let mut t = 0i64;
            for _ in 0..60 {
                t += rnd(400) as i64;
                match rnd(9) {
                    0 | 1 => path.out.ring.set_hold(true),
                    2 => path.out.ring.set_hold(false),
                    3 => path.drop_queued_audio(),
                    4 => {
                        let c = OutputCorrection::StartAt {
                            at_ms: (t + rnd(400) as i64) as u64,
                        };
                        path.apply_correction(c, t * MS, |ms| ms as i64 * MS);
                    }
                    5 => path.cancel_start(),
                    6 => {
                        path.renegotiate = true;
                        path.poll_output(None);
                    }
                    7 => {
                        state.lock().unwrap().presentation = match rnd(3) {
                            0 => None,
                            1 => Some(Presentation::Unavailable),
                            _ => Some(Presentation::At(Timestamp {
                                frame: rnd(100_000) as i64,
                                at_ns: t * MS,
                            })),
                        };
                    }
                    _ => {}
                }
                path.rest(t * MS, rnd(5) == 0, None);
                if state.lock().unwrap().is_open() {
                    hear(&state, rnd(960) as usize + 1);
                }
            }
            path.drop_queued_audio();
            let block = vec![0.5f32; 9_600 * CHANNELS];
            path.pipeline
                .push_counted(&block, 9, None, None, None, 9_600);
            assert!(path.pipeline.write_pending(&mut path.producer));
            path.out.ring.set_hold(false);
            path.rest((t + 20) * MS, false, None);
            // Skips and silences are not used here, so the next frame is audible.
            assert_eq!(hear(&state, 16)[0], 0.5, "round {round}");
        }
    }
}
