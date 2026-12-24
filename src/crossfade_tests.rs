use super::*;

use std::sync::atomic::AtomicUsize;

/// What reached the output, and how much of it the device has yet to play.
#[derive(Default)]
struct Output {
    heard: Mutex<Vec<f64>>,
    queued: AtomicUsize,
    stops: AtomicUsize,
}

struct OutputSink(Arc<Output>);

impl Sink for OutputSink {
    fn start(&mut self) -> SinkResult<()> {
        Ok(())
    }

    fn stop(&mut self) -> SinkResult<()> {
        self.0.stops.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn write(&mut self, packet: AudioPacket, _: &mut Converter) -> SinkResult<()> {
        let samples = packet.samples().unwrap();
        self.0.heard.lock().unwrap().extend_from_slice(samples);
        let frames = samples.len() / CHANNELS;
        // A full queue blocks the writer while the device plays it down.
        if self.0.queued.fetch_add(frames, Ordering::SeqCst) + frames > QUEUE {
            self.0.queued.store(QUEUE, Ordering::SeqCst);
        }
        Ok(())
    }
}

/// The output's queue: the 200 ms the real one holds.
const QUEUE: usize = 8_820;
const PACKET: usize = 512;

struct Rig {
    stage: Crossfader,
    output: Arc<Output>,
    control: Arc<AudioControl>,
    started: Arc<AtomicU64>,
    follower: Follower,
}

impl Rig {
    fn new(seconds: u8) -> Self {
        let control = AudioControl::new(crate::sink::DEFAULT_BUFFER_MS);
        let settings = SharedMix::default();
        settings.set_crossfade_seconds(seconds);
        control.mix().set_settings(settings);
        control.mix().set_successor(true);
        let output = Arc::new(Output::default());
        let started = Arc::new(AtomicU64::new(UNREAD));
        let mut stage = Crossfader::new(
            Box::new(OutputSink(Arc::clone(&output))),
            Arc::clone(&control),
            Arc::clone(&started),
            Arc::default(),
        );
        let room = Arc::clone(&output);
        stage.room = Box::new(move || room.queued.load(Ordering::SeqCst) < QUEUE);
        Self {
            stage,
            output,
            control,
            started,
            follower: Follower::default(),
        }
    }

    fn event(&mut self, mut event: PlayerEvent) -> Option<u32> {
        self.control.handle_player_event(&event);
        self.follower.follow(&mut event, self.control.mix())
    }

    /// A song starting as librespot starts one.
    fn start_song(&mut self, album: &str, number: u32, seconds: u32) {
        self.event(changed(album, number, seconds));
        self.started.store(1.0f64.to_bits(), Ordering::SeqCst);
    }

    /// Decodes `frames` of `level` as fast as the sink takes them, which is
    /// how librespot does it.
    fn decode(&mut self, level: f64, frames: usize) {
        for sent in (0..frames).step_by(PACKET) {
            let frames = PACKET.min(frames - sent);
            self.stage
                .write(
                    AudioPacket::Samples(vec![level; frames * CHANNELS]),
                    &mut Converter::new(None),
                )
                .unwrap();
        }
    }

    /// The device plays `frames`.
    fn play(&self, frames: usize) {
        let _ = self
            .output
            .queued
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |queued| {
                Some(queued.saturating_sub(frames))
            });
    }

    fn end_song(&mut self) {
        self.event(PlayerEvent::EndOfTrack {
            play_request_id: 1,
            track_id: uri(),
        });
    }

    /// The left channel of what reached the output.
    fn heard(&self) -> Vec<f64> {
        let heard = self.output.heard.lock().unwrap();
        heard.iter().step_by(CHANNELS).copied().collect()
    }
}

fn uri() -> librespot_core::SpotifyUri {
    librespot_core::SpotifyUri::from_uri("spotify:track:14XWXWv5FoCbFzLksawpEe").unwrap()
}

fn item(unique_fields: UniqueFields, seconds: u32) -> AudioItem {
    AudioItem {
        track_id: uri(),
        uri: uri().to_uri(),
        files: Default::default(),
        name: "Song".into(),
        covers: vec![],
        language: vec![],
        duration_ms: seconds * 1_000,
        is_explicit: false,
        availability: Ok(()),
        alternatives: None,
        unique_fields,
    }
}

fn changed(album: &str, number: u32, seconds: u32) -> PlayerEvent {
    let fields = UniqueFields::Track {
        artists: Default::default(),
        album: album.into(),
        album_artists: vec!["Artist".into()],
        popularity: 0,
        number,
        disc_number: 1,
    };
    PlayerEvent::TrackChanged {
        audio_item: Box::new(item(fields, seconds)),
    }
}

const SECOND: usize = SAMPLE_RATE as usize;

#[test]
fn off_passes_packets_straight_through() {
    let mut rig = Rig::new(0);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, SECOND);
    assert_eq!(rig.heard(), vec![0.5; SECOND]);
    assert_eq!(rig.control.mix().held(), Duration::ZERO);
}

#[test]
fn the_end_of_a_song_is_held_and_nothing_is_lost() {
    let mut rig = Rig::new(2);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, 5 * SECOND);
    let held = rig.control.mix().held();
    assert!(
        held >= Duration::from_millis(1_900) && held <= Duration::from_millis(2_100),
        "{held:?}"
    );
    let heard = rig.heard().len();
    // `held` is told in whole milliseconds.
    assert!((heard + frames_in(held) as usize).abs_diff(5 * SECOND) <= SECOND / 1_000);
}

#[test]
fn songs_from_different_albums_cross_with_equal_power() {
    let mut rig = Rig::new(2);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, 5 * SECOND);
    rig.end_song();
    rig.start_song("Two", 1, 200);
    rig.decode(0.25, 6 * SECOND);
    let heard = rig.heard();
    // The curve's first frame is still the first song alone.
    let start = heard.iter().position(|s| *s != 0.5).unwrap() - 1;
    let end = start + heard[start..].iter().position(|s| *s == 0.25).unwrap();
    // The fade covers what was held: the two seconds asked for.
    assert!(
        (end - start).abs_diff(2 * SECOND) <= SECOND / 10,
        "{}",
        end - start
    );
    // Nothing of the first song is missing before or during the fade.
    assert_eq!(end, 5 * SECOND);
    let length = end - start;
    for (index, sample) in heard[start..end].iter().enumerate() {
        let turn = index as f64 / length as f64 * std::f64::consts::FRAC_PI_2;
        let expected = 0.5 * turn.cos() + 0.25 * turn.sin();
        assert!((sample - expected).abs() < 1e-9, "frame {index}: {sample}");
    }
    // No step from one frame to the next that could click.
    assert!(
        heard
            .windows(2)
            .all(|pair| (pair[0] - pair[1]).abs() < 1e-4)
    );
    // The second song lost none of its samples to the fade either.
    let held = frames_in(rig.control.mix().held()) as usize;
    assert!((heard.len() - start + held).abs_diff(6 * SECOND) <= SECOND / 1_000);
}

#[test]
fn songs_in_album_order_join_without_a_fade() {
    let mut rig = Rig::new(4);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, 6 * SECOND);
    rig.end_song();
    rig.start_song("One", 2, 200);
    rig.decode(0.25, 6 * SECOND);
    let heard = rig.heard();
    assert!(heard[..6 * SECOND].iter().all(|s| *s == 0.5));
    assert!(heard[6 * SECOND..].iter().all(|s| *s == 0.25));
}

#[test]
fn a_song_chosen_elsewhere_cuts_what_is_held() {
    let mut rig = Rig::new(4);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, 6 * SECOND);
    let before = rig.heard().len();
    // No end of track: another device picked a song.
    rig.start_song("Two", 1, 200);
    rig.decode(0.25, SECOND);
    assert!(rig.heard()[before..].iter().all(|s| *s == 0.25));
}

#[test]
fn a_skip_here_drops_what_is_held() {
    let mut rig = Rig::new(4);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, 6 * SECOND);
    rig.control.interrupt();
    let before = rig.heard().len();
    rig.control.track_changed();
    rig.start_song("Two", 1, 200);
    rig.decode(0.25, SECOND);
    assert!(rig.heard()[before..].iter().all(|s| *s == 0.25));
}

#[test]
fn a_seek_drops_what_is_held() {
    let mut rig = Rig::new(4);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, 6 * SECOND);
    rig.event(PlayerEvent::Seeked {
        play_request_id: 1,
        track_id: uri(),
        position_ms: 90_000,
    });
    assert_eq!(rig.control.mix().held(), Duration::ZERO);
    let before = rig.heard().len();
    rig.decode(0.25, SECOND);
    assert!(rig.heard()[before..].iter().all(|s| *s == 0.25));
}

#[test]
fn positions_are_those_heard_and_a_pause_seeks_back_to_them() {
    let mut rig = Rig::new(4);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, 10 * SECOND);
    let held = rig.control.mix().held().as_millis() as u32;
    assert!(held > 3_900);
    let mut event = PlayerEvent::PositionChanged {
        play_request_id: 1,
        track_id: uri(),
        position_ms: 10_000,
    };
    assert_eq!(rig.follower.follow(&mut event, rig.control.mix()), None);
    assert!(matches!(
        event,
        PlayerEvent::PositionChanged { position_ms, .. } if position_ms == 10_000 - held
    ));
    let back = rig.event(PlayerEvent::Paused {
        play_request_id: 1,
        track_id: uri(),
        position_ms: 10_000,
    });
    assert_eq!(back, Some(10_000 - held));
}

#[test]
fn the_last_song_plays_out_when_nothing_follows() {
    let mut rig = Rig::new(4);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, 6 * SECOND);
    rig.end_song();
    rig.stage.stop().unwrap();
    assert_eq!(rig.heard(), vec![0.5; 6 * SECOND]);
    assert_eq!(rig.output.stops.load(Ordering::SeqCst), 1);
}

#[test]
fn what_is_held_shrinks_without_a_stall_when_the_queue_runs_out() {
    let mut rig = Rig::new(4);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, 6 * SECOND);
    rig.control.mix().set_successor(false);
    let before = rig.heard().len();
    rig.decode(0.5, PACKET);
    assert!(
        rig.heard().len() - before <= 2 * PACKET + 2 * CHUNK,
        "one write hands on little more than it took"
    );
    rig.decode(0.5, 6 * SECOND);
    assert_eq!(rig.control.mix().held(), Duration::ZERO);
    assert_eq!(rig.heard().len(), 12 * SECOND + PACKET);
}

#[test]
fn a_pause_keeps_what_is_held() {
    let mut rig = Rig::new(4);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, 6 * SECOND);
    let heard = rig.heard().len();
    rig.stage.stop().unwrap();
    assert_eq!(rig.heard().len(), heard);
    assert!(rig.control.mix().held() > Duration::from_secs(3));
}

#[test]
fn a_late_next_song_still_fades_the_one_before() {
    let mut rig = Rig::new(2);
    rig.start_song("One", 1, 200);
    rig.decode(0.5, 5 * SECOND);
    rig.end_song();
    rig.start_song("Two", 1, 200);
    // Its first packet, then nothing while the output goes on playing.
    for _ in 0..200 {
        rig.play(PACKET);
        rig.stage
            .write(AudioPacket::Samples(Vec::new()), &mut Converter::new(None))
            .unwrap();
    }
    let heard = rig.heard();
    assert!(heard.last().copied().unwrap() < 0.01, "faded out");
    assert!(
        heard
            .windows(2)
            .all(|pair| (pair[0] - pair[1]).abs() < 1e-4)
    );
}

#[test]
fn transitions_follow_what_the_songs_are() {
    let song = |album: &str, disc, number, seconds: u32| Song {
        episode: false,
        duration_ms: seconds * 1_000,
        album: Some((album.into(), vec![], disc, number)),
    };
    let episode = Song {
        episode: true,
        duration_ms: 3_600_000,
        album: None,
    };
    let fade = 4 * u64::from(SAMPLE_RATE);
    let one = song("A", 1, 3, 200);
    let other = song("B", 1, 1, 200);
    let choose = |ended, before: &Song, next: &Song| transition(fade, ended, Some(before), next);
    assert_eq!(choose(true, &one, &other), Transition::Blend(fade));
    assert_eq!(choose(false, &one, &other), Transition::Cut);
    assert_eq!(
        choose(true, &one, &song("A", 1, 4, 200)),
        Transition::Gapless
    );
    assert_eq!(
        choose(true, &one, &song("A", 2, 1, 200)),
        Transition::Gapless
    );
    // Out of order, as shuffle plays an album, it fades.
    assert_eq!(
        choose(true, &one, &song("A", 1, 7, 200)),
        Transition::Blend(fade)
    );
    assert_eq!(choose(true, &one, &episode), Transition::Gapless);
    assert_eq!(choose(true, &episode, &one), Transition::Gapless);
    // Half of a short song at most.
    assert_eq!(
        choose(true, &one, &song("C", 1, 1, 6)),
        Transition::Blend(3 * u64::from(SAMPLE_RATE))
    );
    assert_eq!(transition(0, true, Some(&one), &other), Transition::Gapless);
}

fn episode(seconds: u32) -> PlayerEvent {
    let fields = UniqueFields::Episode {
        description: String::new(),
        publish_time: librespot_core::date::Date::now_utc(),
        show_name: "Show".into(),
    };
    PlayerEvent::TrackChanged {
        audio_item: Box::new(item(fields, seconds)),
    }
}

#[test]
fn episodes_play_at_the_speed_asked_and_songs_do_not() {
    let mut rig = Rig::new(0);
    let settings = SharedMix::default();
    settings.set_podcast_speed(200);
    rig.control.mix().set_settings(Arc::clone(&settings));

    rig.event(episode(600));
    rig.started.store(1.0f64.to_bits(), Ordering::SeqCst);
    assert_eq!(rig.control.mix().speed(), 200);
    rig.decode(0.25, 10 * SECOND);
    let heard = rig.heard().len();
    assert!(heard.abs_diff(5 * SECOND) < SECOND / 20, "{heard}");
    // What the stretch holds is small and counted in the position.
    assert!(rig.control.mix().held() < Duration::from_millis(100));

    // Back to normal speed part way through: nothing is left behind.
    settings.set_podcast_speed(100);
    rig.decode(0.25, SECOND);
    assert_eq!(rig.control.mix().held(), Duration::ZERO);

    settings.set_podcast_speed(200);
    rig.start_song("One", 1, 200);
    assert_eq!(rig.control.mix().speed(), 100);
    let before = rig.heard().len();
    rig.decode(0.5, SECOND);
    assert_eq!(rig.heard().len() - before, SECOND);
}

fn timed(rig: &mut Rig, sleep: Sleep) -> SharedMix {
    let settings = SharedMix::default();
    settings.set_sleep(Some(sleep));
    rig.control.mix().set_settings(Arc::clone(&settings));
    settings
}

#[test]
fn a_sleep_timer_fades_out_without_a_step_and_says_when_done() {
    let mut rig = Rig::new(0);
    rig.start_song("One", 1, 200);
    timed(&mut rig, Sleep::At(Instant::now() + Duration::from_secs(2)));
    rig.decode(0.5, 4 * SECOND);
    let heard = rig.heard();
    assert!(
        heard.len().abs_diff(2 * SECOND) < SECOND / 10,
        "{}",
        heard.len()
    );
    assert!(heard.last().copied().unwrap() < 0.001);
    assert!(
        heard
            .windows(2)
            .all(|pair| (pair[0] - pair[1]).abs() < 0.001)
    );
    assert!(heard.windows(2).skip(2_000).all(|pair| pair[0] >= pair[1]));
    assert!(rig.stage.asleep);
}

#[test]
fn turning_the_timer_off_part_way_brings_the_sound_back_smoothly() {
    let mut rig = Rig::new(0);
    rig.start_song("One", 1, 200);
    let settings = timed(&mut rig, Sleep::At(Instant::now() + SLEEP_FADE));
    rig.decode(0.5, 4 * SECOND);
    settings.set_sleep(None);
    rig.decode(0.5, SECOND);
    let heard = rig.heard();
    assert_eq!(heard.last(), Some(&0.5));
    assert!(
        heard
            .windows(2)
            .all(|pair| (pair[0] - pair[1]).abs() < 0.001)
    );
}

#[test]
fn stopping_at_the_end_of_the_song_fades_it_and_keeps_the_next_quiet() {
    let mut rig = Rig::new(4);
    rig.start_song("One", 1, 200);
    timed(&mut rig, Sleep::EndOfSong);
    rig.decode(0.5, 20 * SECOND);
    assert!(rig.control.mix().held() > SLEEP_FADE - Duration::from_millis(100));
    rig.end_song();
    rig.start_song("Two", 1, 200);
    rig.decode(0.25, 10 * SECOND);
    let heard = rig.heard();
    assert_eq!(
        heard.len(),
        20 * SECOND,
        "all of the song, none of the next"
    );
    assert!(heard.last().copied().unwrap() < 0.001);
    let fade = frames_in(SLEEP_FADE) as usize;
    assert_eq!(heard[heard.len() - fade - SECOND], 0.5);
    assert!(
        heard
            .windows(2)
            .all(|pair| (pair[0] - pair[1]).abs() < 0.001)
    );
    assert!(rig.stage.asleep);
}

#[test]
fn the_last_song_of_all_fades_out_under_the_timer() {
    let mut rig = Rig::new(0);
    rig.start_song("One", 1, 200);
    timed(&mut rig, Sleep::EndOfSong);
    rig.control.mix().set_successor(false);
    rig.decode(0.5, 20 * SECOND);
    rig.end_song();
    rig.stage.stop().unwrap();
    let heard = rig.heard();
    assert_eq!(heard.len(), 20 * SECOND);
    assert!(heard.last().copied().unwrap() < 0.001);
}
