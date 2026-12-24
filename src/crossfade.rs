//! Crossfade between songs in the built-in player.
//!
//! librespot decodes one song at a time, so there is never a second decoder
//! to mix with. Instead [`Crossfader`], the outermost stage of the sink,
//! holds back the last seconds of the song being decoded: librespot runs that
//! far ahead of what is heard, and when the next song starts, its beginning is
//! mixed onto the held end of the one before.
//!
//! Running ahead has two consequences, both handled here:
//!
//! - Positions the player reports are the decoder's. [`Follower::follow`]
//!   takes off what is still held, so the clock, the seek bar and the media
//!   controls show what is heard.
//! - A pause leaves audio held that Spotify believes was played. The follower
//!   asks for a seek back to what was heard, which drops the held audio.
//!
//! Nothing is held, and packets pass straight through, while crossfade is off,
//! an episode plays, or nothing follows the current song.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use librespot_metadata::audio::{AudioItem, UniqueFields};
use librespot_playback::audio_backend::{Sink, SinkResult};
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use librespot_playback::player::PlayerEvent;
use librespot_playback::{NUM_CHANNELS, SAMPLE_RATE};
use librespot_protocol::player::PlayerState;

use crate::sink::AudioControl;
use crate::stretch::{SPEED_RANGE, Stretcher};

/// The longest crossfade offered, in seconds.
pub const MAX_CROSSFADE_SECONDS: u8 = 12;

const CHANNELS: usize = NUM_CHANNELS as usize;

/// The most frames handed on at once: 23 ms.
const CHUNK: usize = 1024;

/// A held stretch this short after a pause is not worth a seek.
const RESYNC_AFTER: Duration = Duration::from_millis(100);

/// What the interface chooses, shared with the player thread.
#[derive(Debug, Default)]
pub struct MixSettings {
    crossfade_ms: AtomicU32,
    /// Podcast speed in percent; zero is as good as never set.
    speed: AtomicU32,
}

pub type SharedMix = Arc<MixSettings>;

impl MixSettings {
    pub fn set_crossfade_seconds(&self, seconds: u8) {
        let seconds = u32::from(seconds.min(MAX_CROSSFADE_SECONDS));
        self.crossfade_ms.store(seconds * 1_000, Ordering::Relaxed);
    }

    /// How fast episodes play, in percent of normal speed.
    pub fn set_podcast_speed(&self, percent: u32) {
        self.speed.store(percent, Ordering::Relaxed);
    }

    fn podcast_speed(&self) -> u32 {
        match self.speed.load(Ordering::Relaxed) {
            0 => 100,
            percent => percent.clamp(*SPEED_RANGE.start(), *SPEED_RANGE.end()),
        }
    }

    fn crossfade_frames(&self) -> u64 {
        frames_in(Duration::from_millis(u64::from(
            self.crossfade_ms.load(Ordering::Relaxed),
        )))
    }
}

fn frames_in(length: Duration) -> u64 {
    length.as_millis() as u64 * u64::from(SAMPLE_RATE) / 1_000
}

fn length_of(frames: u64) -> Duration {
    Duration::from_millis(frames * 1_000 / u64::from(SAMPLE_RATE))
}

/// How one song gives way to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    /// Mix the next song over at most this many frames of the one before.
    Blend(u64),
    /// Play the next song right after the one before.
    Gapless,
    /// Drop what is held of the one before: it was replaced.
    Cut,
}

/// What the player's events tell the sink, and the sink tells them back.
#[derive(Default)]
pub struct MixControl {
    settings: Mutex<SharedMix>,
    /// Bumped whenever everything held is out of date.
    generation: AtomicU64,
    /// Something plays after the current song.
    successor: AtomicBool,
    /// The newest song may be held back: it is not an episode.
    music: AtomicBool,
    /// The decoder finished its song and no other has started.
    ending: AtomicBool,
    /// The newest transition and how many there have been.
    decision: Mutex<(u64, Option<Transition>)>,
    /// The transition the sink's newest audio belongs to, and how many of its
    /// frames are still held.
    held_of: AtomicU64,
    held: AtomicU64,
    /// Frames taken in to change the speed and not yet heard.
    stretching: AtomicU64,
}

impl MixControl {
    pub fn set_settings(&self, settings: SharedMix) {
        *self.settings.lock().unwrap_or_else(PoisonError::into_inner) = settings;
    }

    fn crossfade_frames(&self) -> u64 {
        self.settings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .crossfade_frames()
    }

    /// Drops whatever the sink holds.
    pub fn reset(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.held.store(0, Ordering::SeqCst);
        self.stretching.store(0, Ordering::SeqCst);
        self.ending.store(false, Ordering::SeqCst);
    }

    pub fn set_successor(&self, successor: bool) {
        self.successor.store(successor, Ordering::Relaxed);
    }

    fn decide(&self, transition: Transition) {
        let mut decision = self.decision.lock().unwrap_or_else(PoisonError::into_inner);
        *decision = (decision.0 + 1, Some(transition));
    }

    fn decision(&self) -> (u64, Option<Transition>) {
        *self.decision.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How much of the newest song is decoded and not yet handed on.
    pub fn held(&self) -> Duration {
        let held = if self.held_of.load(Ordering::SeqCst) == self.decision().0 {
            self.held.load(Ordering::SeqCst)
        } else {
            0
        };
        length_of(held + self.stretching.load(Ordering::SeqCst))
    }

    /// How fast the newest song plays, in percent: only episodes change.
    pub fn speed(&self) -> u32 {
        if self.music.load(Ordering::Relaxed) {
            100
        } else {
            self.settings
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .podcast_speed()
        }
    }

    /// Frames the sink keeps back before it hands any on.
    fn hold_frames(&self) -> u64 {
        if self.music.load(Ordering::Relaxed) && self.successor.load(Ordering::Relaxed) {
            self.crossfade_frames()
        } else {
            0
        }
    }
}

/// What a song is, as far as a transition cares.
#[derive(Clone, Debug, Default)]
struct Song {
    episode: bool,
    duration_ms: u32,
    album: Option<(String, Vec<String>, u32, u32)>,
}

impl Song {
    fn of(item: &AudioItem) -> Self {
        let album = match &item.unique_fields {
            UniqueFields::Track {
                album,
                album_artists,
                number,
                disc_number,
                ..
            } => Some((album.clone(), album_artists.clone(), *disc_number, *number)),
            _ => None,
        };
        Self {
            episode: matches!(item.unique_fields, UniqueFields::Episode { .. }),
            duration_ms: item.duration_ms,
            album,
        }
    }

    /// Whether `next` follows this song on its album, where the two were
    /// often made to run into each other.
    fn runs_into(&self, next: &Self) -> bool {
        let (Some((album, artists, disc, number)), Some(next)) = (&self.album, &next.album) else {
            return false;
        };
        *album == next.0
            && *artists == next.1
            && ((*disc == next.2 && number + 1 == next.3) || (disc + 1 == next.2 && next.3 == 1))
    }
}

fn transition(crossfade: u64, ended: bool, before: Option<&Song>, next: &Song) -> Transition {
    if !ended {
        return Transition::Cut;
    }
    let Some(before) = before else {
        return Transition::Gapless;
    };
    if crossfade == 0 || before.episode || next.episode || before.runs_into(next) {
        return Transition::Gapless;
    }
    // A short song is not faded for more than half of itself.
    let half = |song: &Song| frames_in(Duration::from_millis(u64::from(song.duration_ms) / 2));
    Transition::Blend(crossfade.min(half(before)).min(half(next)))
}

/// Follows the player's events on the runtime: it chooses each transition and
/// turns the decoder's positions into the positions heard.
#[derive(Default)]
pub struct Follower {
    song: Option<Song>,
    ended: bool,
}

impl Follower {
    /// Notes `event`, rewriting its position to what is heard. Returns the
    /// position to seek back to, when a pause left audio held.
    pub fn follow(&mut self, event: &mut PlayerEvent, mix: &MixControl) -> Option<u32> {
        match event {
            PlayerEvent::EndOfTrack { .. } => {
                self.ended = true;
                mix.ending.store(true, Ordering::SeqCst);
            }
            PlayerEvent::Stopped { .. } => {
                self.ended = false;
                self.song = None;
            }
            PlayerEvent::TrackChanged { audio_item } => {
                let next = Song::of(audio_item);
                let chosen = transition(
                    mix.crossfade_frames(),
                    std::mem::take(&mut self.ended),
                    self.song.as_ref(),
                    &next,
                );
                mix.ending.store(false, Ordering::SeqCst);
                mix.music.store(!next.episode, Ordering::Relaxed);
                self.song = Some(next);
                mix.decide(chosen);
            }
            PlayerEvent::Playing { position_ms, .. }
            | PlayerEvent::PositionChanged { position_ms, .. }
            | PlayerEvent::PositionCorrection { position_ms, .. } => {
                *position_ms = position_ms.saturating_sub(mix.held().as_millis() as u32);
            }
            PlayerEvent::Paused { position_ms, .. } => {
                let held = mix.held();
                *position_ms = position_ms.saturating_sub(held.as_millis() as u32);
                if held > RESYNC_AFTER {
                    return Some(*position_ms);
                }
            }
            _ => {}
        }
        None
    }
}

/// Whether anything plays after the current song.
fn has_successor(state: &PlayerState) -> bool {
    state.options.repeating_context
        || state.options.repeating_track
        || state
            .next_tracks
            .iter()
            .any(|track| track.uri != "spotify:delimiter")
}

/// Tells the sink whether there is a song to crossfade into.
pub async fn watch_successor(
    mut states: tokio::sync::watch::Receiver<Option<PlayerState>>,
    control: Arc<AudioControl>,
) {
    states.mark_changed();
    while states.changed().await.is_ok() {
        let successor = states
            .borrow_and_update()
            .as_ref()
            .is_some_and(has_successor);
        control.mix().set_successor(successor);
    }
}

/// The audio of one song, or of one start of it, not yet handed on.
struct Segment {
    samples: VecDeque<f64>,
    /// The factor librespot normalised it by.
    factor: u64,
    /// The decision this segment answers, and how it follows the one before.
    decision: u64,
    transition: Option<Transition>,
}

impl Segment {
    fn frames(&self) -> usize {
        self.samples.len() / CHANNELS
    }

    fn take(&mut self, frames: usize) -> Vec<f64> {
        self.samples.drain(..frames * CHANNELS).collect()
    }
}

/// A crossfade under way: frames mixed and frames in all.
#[derive(Clone, Copy)]
struct Fade {
    done: usize,
    length: usize,
}

/// Marks the factor cell as read, so the next song's store shows as new.
const UNREAD: u64 = u64::MAX;

/// Whether the output would take more sound without making the writer wait.
type Room = Box<dyn Fn() -> bool + Send>;

/// Holds back the end of each song and mixes the next one onto it.
pub struct Crossfader {
    inner: Box<dyn Sink>,
    control: Arc<AudioControl>,
    /// librespot stores each song's normalisation factor here as it starts,
    /// which is how this thread learns that a new one has.
    started: Arc<AtomicU64>,
    /// The factor of the audio being handed on, for the visualisers.
    factor: Arc<AtomicU64>,
    segments: VecDeque<Segment>,
    fade: Option<Fade>,
    generation: u64,
    last_factor: u64,
    room: Room,
    converter: Converter,
    stretcher: Stretcher,
}

impl Crossfader {
    pub fn new(
        inner: Box<dyn Sink>,
        control: Arc<AudioControl>,
        started: Arc<AtomicU64>,
        factor: Arc<AtomicU64>,
    ) -> Self {
        let room = Arc::clone(&control);
        Self {
            inner,
            started,
            factor,
            segments: VecDeque::new(),
            fade: None,
            generation: control.mix().generation.load(Ordering::SeqCst),
            last_factor: 1.0f64.to_bits(),
            room: Box::new(move || room.output_has_room()),
            control,
            converter: Converter::new(None),
            stretcher: Stretcher::default(),
        }
    }

    fn clear(&mut self) {
        self.segments.clear();
        self.fade = None;
        self.stretcher.reset();
        self.publish();
    }

    /// Whether what is held has been made out of date since last asked.
    fn stale(&mut self) -> bool {
        let generation = self.control.mix().generation.load(Ordering::SeqCst);
        let stale = generation != self.generation || self.control.waiting_for_track();
        self.generation = generation;
        stale
    }

    fn frames(&self) -> u64 {
        self.segments.iter().map(|s| s.frames() as u64).sum()
    }

    fn publish(&self) {
        let mix = self.control.mix();
        let newest = self.segments.back();
        mix.held.store(
            newest.map_or(0, |segment| segment.frames() as u64),
            Ordering::SeqCst,
        );
        mix.stretching
            .store(self.stretcher.pending() as u64, Ordering::SeqCst);
        if let Some(newest) = newest {
            mix.held_of.store(newest.decision, Ordering::SeqCst);
        }
    }

    fn accept(&mut self, samples: &[f64]) {
        let started = self.started.swap(UNREAD, Ordering::SeqCst);
        let mix = self.control.mix();
        if started != UNREAD || self.segments.is_empty() {
            if started != UNREAD {
                self.last_factor = started;
            }
            let (count, transition) = mix.decision();
            let previous = self.segments.back().map(|segment| segment.decision);
            // The event choosing a new song's transition can still be on its
            // way; it is asked for again when the fade comes due.
            let chosen = previous.is_none_or(|previous| count > previous);
            self.segments.push_back(Segment {
                samples: VecDeque::new(),
                factor: self.last_factor,
                decision: count + u64::from(!chosen),
                transition: transition.filter(|_| chosen),
            });
        }
        if let Some(newest) = self.segments.back_mut() {
            newest.samples.extend(samples);
        }
    }

    /// The next stretch to hand on, or `None` while more must be decoded.
    fn pull(&mut self) -> Option<Vec<f64>> {
        loop {
            let front_frames = self.segments.front()?.frames();
            if self.segments.len() == 1 {
                if front_frames == 0 {
                    return None;
                }
                return Some(self.emit(front_frames.min(CHUNK)));
            }
            if self.segments[1].transition.is_none() {
                let (count, transition) = self.control.mix().decision();
                if count >= self.segments[1].decision {
                    self.segments[1].transition = transition;
                    self.segments[1].decision = count;
                }
            }
            if front_frames == 0 {
                self.segments.pop_front();
                self.fade = None;
                continue;
            }
            match self.segments[1].transition {
                Some(Transition::Cut) => {
                    self.segments.pop_front();
                    self.fade = None;
                }
                Some(Transition::Gapless) => return Some(self.emit(front_frames.min(CHUNK))),
                Some(Transition::Blend(length)) => {
                    let length = length as usize;
                    if self.fade.is_none() && front_frames > length {
                        return Some(self.emit((front_frames - length).min(CHUNK)));
                    }
                    return self.mix(front_frames);
                }
                None => {
                    // Play what no crossfade could reach while waiting.
                    let reach = self.control.mix().crossfade_frames() as usize;
                    let free = front_frames.saturating_sub(reach);
                    if free > 0 {
                        return Some(self.emit(free.min(CHUNK)));
                    }
                    if !(self.room)() {
                        return None;
                    }
                    // The output is about to run dry: play on without a fade.
                    self.segments[1].transition = Some(Transition::Gapless);
                }
            }
        }
    }

    fn emit(&mut self, frames: usize) -> Vec<f64> {
        let front = &mut self.segments[0];
        self.factor.store(front.factor, Ordering::Relaxed);
        front.take(frames)
    }

    /// Mixes the next stretch of the two songs with an equal-power curve,
    /// which holds the loudness level between songs that have nothing to do
    /// with each other. The limiter downstream takes the peaks.
    fn mix(&mut self, front_frames: usize) -> Option<Vec<f64>> {
        let fade = *self.fade.get_or_insert(Fade {
            done: 0,
            length: front_frames,
        });
        let incoming = self.segments[1].frames();
        let frames = if incoming > 0 {
            CHUNK.min(front_frames).min(incoming)
        } else if (self.room)() {
            // The next song is late: the one before fades out on time.
            CHUNK.min(front_frames)
        } else {
            return None;
        };
        let mut out = self.segments[0].take(frames);
        let next = if incoming > 0 {
            self.segments[1].take(frames)
        } else {
            Vec::new()
        };
        self.factor
            .store(self.segments[1].factor, Ordering::Relaxed);
        for (index, frame) in out.as_chunks_mut::<CHANNELS>().0.iter_mut().enumerate() {
            let turn =
                (fade.done + index) as f64 / fade.length as f64 * std::f64::consts::FRAC_PI_2;
            let (rising, falling) = turn.sin_cos();
            for (channel, sample) in frame.iter_mut().enumerate() {
                let next = next.get(index * CHANNELS + channel).copied().unwrap_or(0.0);
                *sample = *sample * falling + next * rising;
            }
        }
        self.fade = Some(Fade {
            done: fade.done + frames,
            ..fade
        });
        Some(out)
    }

    /// Hands `samples` to the output, at the speed asked for.
    fn forward(&mut self, mut samples: Vec<f64>, converter: &mut Converter) -> SinkResult<()> {
        let speed = self.control.mix().speed();
        if speed != 100 {
            let mut stretched = Vec::new();
            self.stretcher.process(&samples, speed, &mut stretched);
            samples = stretched;
        } else if !self.stretcher.is_empty() {
            let mut rest = Vec::new();
            self.stretcher.flush(&mut rest);
            rest.append(&mut samples);
            samples = rest;
        }
        if samples.is_empty() {
            return Ok(());
        }
        self.inner.write(AudioPacket::Samples(samples), converter)
    }
}

impl Sink for Crossfader {
    fn start(&mut self) -> SinkResult<()> {
        self.inner.start()
    }

    fn stop(&mut self) -> SinkResult<()> {
        // The last song has nothing to fade into: play out what is held. A
        // pause keeps it, and the seek back that follows drops it.
        if self.control.mix().ending.load(Ordering::SeqCst) && !self.stale() {
            let mut converter = std::mem::replace(&mut self.converter, Converter::new(None));
            while !self.stale() {
                let Some(samples) = self.pull() else {
                    break;
                };
                if let Err(error) = self.forward(samples, &mut converter) {
                    // librespot exits the process when a sink cannot stop.
                    log::warn!("couldn't play out the end of the song: {error}");
                    break;
                }
            }
            let mut rest = Vec::new();
            self.stretcher.flush(&mut rest);
            if !rest.is_empty()
                && let Err(error) = self.inner.write(AudioPacket::Samples(rest), &mut converter)
            {
                log::warn!("couldn't play out the end of the episode: {error}");
            }
            self.converter = converter;
            self.clear();
        }
        self.inner.stop()
    }

    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        if self.stale() {
            self.clear();
        }
        let hold = self.control.mix().hold_frames();
        // With nothing to hold or held, the packet goes straight on.
        let as_it_is = hold == 0
            && self.segments.is_empty()
            && self.stretcher.is_empty()
            && self.control.mix().speed() == 100;
        if self.control.waiting_for_track() || as_it_is {
            let started = self.started.swap(UNREAD, Ordering::SeqCst);
            if started != UNREAD {
                self.last_factor = started;
                self.factor.store(started, Ordering::Relaxed);
            }
            return self.inner.write(packet, converter);
        }
        let AudioPacket::Samples(samples) = packet else {
            return self.inner.write(packet, converter);
        };
        let arrived = samples.len() / CHANNELS;
        self.accept(&samples);
        // Twice what arrived: what is held shrinks, after crossfade is turned
        // off or the queue runs out, without one long wait in here.
        let allowance = arrived * 2 + CHUNK;
        let mut forwarded = 0;
        while forwarded < allowance && (self.frames() > hold || (self.room)()) {
            if self.stale() {
                self.clear();
                return Ok(());
            }
            let Some(samples) = self.pull() else {
                break;
            };
            forwarded += samples.len() / CHANNELS;
            self.publish();
            self.forward(samples, converter)?;
        }
        if self.segments.len() == 1 && self.segments[0].frames() == 0 && hold == 0 {
            self.segments.clear();
        }
        self.publish();
        Ok(())
    }
}

#[cfg(test)]
#[path = "crossfade_tests.rs"]
mod tests;
