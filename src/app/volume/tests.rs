use super::*;
use crate::app::testing::*;

#[test]
fn volume_conversions_round_trip() {
    assert_eq!(volume_to_percent(u16::MAX), 100);
    assert_eq!(volume_to_percent(0), 0);
    assert_eq!(volume_to_percent(percent_to_volume(70)), 70);
    assert_eq!(percent_to_volume(200), u16::MAX);
}

/// What Spotify reports while a Sonos plays `uri`. The Web API names a
/// Sonos without a device id.
fn sonos_playing(uri: &str) -> PlaybackState {
    PlaybackState {
        device: Some(crate::api::models::Device {
            is_restricted: true,
            ..Default::default()
        }),
        item: Some(queued_song(uri)),
        is_playing: true,
        ..Default::default()
    }
}

#[test]
fn playlist_play_on_sonos_keeps_the_clicked_song_over_repeated_old_polls() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.selected_device = Some("sonos".into());
    let previous = "spotify:track:previous";
    let selected = "spotify:track:selected";
    app.remote = Some(RemoteSnapshot {
        state: sonos_playing(previous),
        received_at: Instant::now(),
    });
    app.apply(
        Action::PlayFromRow {
            context: pl1_row(),
            uri: selected.into(),
            index: 0,
        },
        &egui::Context::default(),
    );

    for reported in [
        Some(previous),
        None,
        Some(previous),
        Some(previous),
        Some(selected),
    ] {
        app.remote_poll_seq += 1;
        app.handle_api(ApiResponse::PlaybackState {
            seq: app.remote_poll_seq,
            result: Ok(reported.map(sonos_playing)),
        });
        assert_eq!(app.current_track_uri().as_deref(), Some(selected));
        assert!(app.row_is_played_copy(&pl1_row(), 0, selected));
        assert_eq!(app.intent_track.is_some(), reported != Some(selected));
    }
    app.backend.shutdown();
}

/// A second pick while the Sonos is still switching to the first, and
/// reports no song, holds out against those empty reports too.
#[test]
fn a_second_sonos_pick_while_the_speaker_reports_no_song_stays_shown() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.selected_device = Some("sonos".into());
    let first = "spotify:track:first";
    let second = "spotify:track:second";
    let empty = || PlaybackState {
        item: None,
        ..sonos_playing(first)
    };
    let report = |app: &mut App, state: PlaybackState| {
        app.remote_poll_seq += 1;
        app.handle_api(ApiResponse::PlaybackState {
            seq: app.remote_poll_seq,
            result: Ok(Some(state)),
        });
    };
    app.remote = Some(RemoteSnapshot {
        state: sonos_playing("spotify:track:previous"),
        received_at: Instant::now(),
    });
    let pick = |app: &mut App, uri: &str, index| {
        app.apply(
            Action::PlayFromRow {
                context: pl1_row(),
                uri: uri.into(),
                index,
            },
            &egui::Context::default(),
        );
    };
    pick(&mut app, first, 0);
    report(&mut app, empty());
    assert_eq!(app.current_track_uri().as_deref(), Some(first));

    pick(&mut app, second, 1);
    for state in [empty(), empty(), sonos_playing(first), empty()] {
        report(&mut app, state);
        assert_eq!(app.current_track_uri().as_deref(), Some(second));
        assert!(app.row_is_played_copy(&pl1_row(), 1, second));
    }
    app.backend.shutdown();
}

#[test]
fn soloist_output_volume_is_local_only_when_mac_capture_is_ready() {
    let mut app = remote_volume_app();
    let id = app
        .remote
        .as_ref()
        .unwrap()
        .state
        .device
        .as_ref()
        .unwrap()
        .id
        .clone();
    app.settings.soloist_enabled = true;
    app.soloist_device_id = id;
    app.soloist_status = crate::soloist::Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    };
    app.soloist_audio = true;
    let native_mac = cfg!(all(target_os = "macos", feature = "soloist-native-audio"));
    let builtin = app.settings.volume;
    // Slider motion changes the volume at once: the local fader on a Mac,
    // otherwise a command over Soloist's own socket.
    app.set_volume(25, false);
    assert_eq!(app.now_playing().unwrap().volume_percent, 25);
    app.set_volume(0, true);
    assert_eq!(app.now_playing().unwrap().volume_percent, 0);
    assert_eq!(app.remote_volume_request, if native_mac { 0 } else { 2 });
    assert_eq!(app.settings.volume, builtin);
    if native_mac {
        assert!(app.pending_remote_volume.is_none());
        report_remote_volume(&mut app, 20, Some(75));
        assert_eq!(
            app.now_playing().unwrap().volume_percent,
            0,
            "phone volume must not move the local fader"
        );
        let ctx = egui::Context::default();
        app.apply(Action::VolumeBy(5), &ctx);
        assert_eq!(app.now_playing().unwrap().volume_percent, 5);
        app.apply(Action::ToggleMute, &ctx);
        assert_eq!(app.now_playing().unwrap().volume_percent, 0);
        app.apply(Action::ToggleMute, &ctx);
        assert_eq!(app.now_playing().unwrap().volume_percent, 5);
        // Capture failure immediately restores the real source control.
        app.soloist_audio = false;
        assert_eq!(app.now_playing().unwrap().volume_percent, 75);
        app.set_volume(40, true);
        assert_eq!(app.remote_volume_request, 1);
        // Another device never uses the Mac's private fader.
        app.soloist_audio = true;
        app.soloist_device_id = Some("different-device".into());
        app.set_volume(60, true);
        assert_eq!(app.remote_volume_request, 2);
        assert_eq!(
            app.backend.soloist_output_volume.percent(),
            40,
            "the fader keeps the level chosen while capture was down"
        );
    }
    app.backend.shutdown();
}

/// A level chosen before Mac capture takes over is the level heard after
/// it, and one chosen after it is where Soloist's player starts next time:
/// the handover never jumps the volume away from the slider.
#[test]
fn soloist_volume_survives_the_mac_capture_handover() {
    if !cfg!(all(target_os = "macos", feature = "soloist-native-audio")) {
        return;
    }
    let mut app = remote_volume_app();
    let id = app
        .remote
        .as_ref()
        .unwrap()
        .state
        .device
        .as_ref()
        .unwrap()
        .id
        .clone();
    app.settings.soloist_enabled = true;
    app.soloist_device_id = id;
    app.soloist_status = crate::soloist::Status::Ready {
        name: "owned".into(),
        version: "test".into(),
        expires: u64::MAX,
    };

    // #given Soloist playing before capture is ready, at the default fader
    app.soloist_audio = false;
    assert_eq!(app.backend.soloist_output_volume.percent(), 100);

    // #when the slider moves to 30% and capture then takes over
    app.set_volume(30, true);
    app.soloist_audio = true;

    // #then the fader plays the 30% that was chosen
    assert_eq!(app.backend.soloist_output_volume.percent(), 30);
    assert_eq!(app.now_playing().unwrap().volume_percent, 30);

    // #when the slider moves after the handover
    app.set_volume(55, true);

    // #then Soloist's player will start at 55% next time, too
    assert_eq!(app.backend.soloist_output_volume.remembered(), Some(55));
    app.backend.shutdown();
}

/// Dragging moves Soloist's volume as you go (#1136): it costs no Web API
/// request. Any other device still gets one write, on release.
#[test]
fn a_volume_drag_reaches_our_own_soloist_before_the_release() {
    let mut app = remote_volume_app();
    app.set_volume(40, false);
    assert!(app.pending_remote_volume.is_none());

    app.soloist_device_id = app
        .remote
        .as_ref()
        .unwrap()
        .state
        .device
        .as_ref()
        .unwrap()
        .id
        .clone();
    app.set_volume(41, false);
    assert_eq!(app.pending_remote_volume.as_ref().unwrap().percent, 41);

    // Inside the pace the drag waits, but the release always goes out.
    app.set_volume(42, false);
    assert_eq!(app.pending_remote_volume.as_ref().unwrap().percent, 41);
    app.set_volume(43, true);
    assert_eq!(app.pending_remote_volume.as_ref().unwrap().percent, 43);
}

/// Moves the last volume write back by the drag's pace, as if the
/// pointer had taken that long.
fn past_volume_pace(app: &mut App) {
    app.remote_volume_sent_at = app
        .remote_volume_sent_at
        .map(|sent| sent - REMOTE_VOLUME_PACE);
}

#[test]
fn a_volume_drag_reaches_a_sonos_one_write_at_a_time() {
    let mut app = connect_volume_app();
    let first = app.remote_volume_request + 1;
    app.set_volume(41, false);
    assert_eq!(app.remote_volume_request, first);
    assert_eq!(app.pending_remote_volume.as_ref().unwrap().percent, 41);

    // The drag moves on while that write is on its way: the newest level
    // shows at once and waits, and none sent before it can undo it.
    past_volume_pace(&mut app);
    app.set_volume(45, false);
    app.set_volume(50, false);
    assert_eq!(app.remote_volume_request, first);
    assert_eq!(app.now_playing().unwrap().volume_percent, 50);
    answer_remote_volume(&mut app, first, Ok(()));
    assert_eq!(app.remote_volume_request, first + 1);
    assert_eq!(app.pending_remote_volume.as_ref().unwrap().percent, 50);
    assert!(app.queued_remote_volume.is_none());

    // The release waits behind the drag's last write, then goes last.
    app.set_volume(52, true);
    assert_eq!(app.remote_volume_request, first + 1);
    assert_eq!(app.now_playing().unwrap().volume_percent, 52);
    answer_remote_volume(&mut app, first + 1, Ok(()));
    assert_eq!(app.remote_volume_request, first + 2);
    assert_eq!(app.pending_remote_volume.as_ref().unwrap().percent, 52);

    // A slider held still sends nothing more, answered or not.
    app.set_volume(52, false);
    answer_remote_volume(&mut app, first + 2, Ok(()));
    app.set_volume(52, false);
    assert_eq!(app.remote_volume_request, first + 2);
    assert_eq!(app.now_playing().unwrap().volume_percent, 52);
    app.backend.shutdown();
}

#[test]
fn a_sonos_volume_write_left_unanswered_stops_holding_up_the_next() {
    let mut app = connect_volume_app();
    // Reported without an id, a Sonos is driven over Connect too.
    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.is_restricted = false;
    device.id = None;
    let first = app.remote_volume_request + 1;
    app.set_volume(41, false);
    past_volume_pace(&mut app);
    app.set_volume(45, false);
    assert_eq!(app.remote_volume_request, first);
    assert!(app.queued_remote_volume_due().unwrap() > Instant::now());

    app.remote_volume_sent_at = Some(Instant::now() - REMOTE_VOLUME_WAIT);
    assert!(app.queued_remote_volume_due().unwrap() <= Instant::now());
    app.send_queued_remote_volume();
    assert_eq!(app.remote_volume_request, first + 1);
    // The late answer to the first write settles nothing.
    answer_remote_volume(&mut app, first, Ok(()));
    let pending = app.pending_remote_volume.as_ref().unwrap();
    assert_eq!((pending.percent, pending.written_at), (45, None));

    // A refused write drops the level waiting behind it.
    past_volume_pace(&mut app);
    app.set_volume(60, false);
    assert!(app.queued_remote_volume.is_some());
    answer_remote_volume(
        &mut app,
        first + 1,
        Err(crate::api::ApiError::Network("offline".into())),
    );
    assert!(app.queued_remote_volume.is_none());
    assert_eq!(app.remote_volume_request, first + 1);
    app.backend.shutdown();
}

/// Holding the volume slider on a Sonos never runs into Spotify's limit
/// on the Connect link: a drag writes at most every quarter second and
/// at most `REMOTE_VOLUME_BUDGET` times in half a minute, then only moves
/// the slider, and the release still sends the level it ends on.
#[test]
fn a_long_sonos_volume_drag_stops_writing_before_spotify_limits_it() {
    let mut app = connect_volume_app();
    let start = app.remote_volume_request;

    // Within the pace a drag waits; once the pointer took that long the
    // next level goes out.
    app.set_volume(20, false);
    answer_remote_volume(&mut app, start + 1, Ok(()));
    app.set_volume(21, false);
    assert_eq!(app.remote_volume_request, start + 1);
    past_volume_pace(&mut app);
    app.set_volume(22, false);
    assert_eq!(app.remote_volume_request, start + 2);
    answer_remote_volume(&mut app, start + 2, Ok(()));

    // A drag held three times as long as the budget lasts, every write
    // answered at once, sends only the budget.
    for step in 0..REMOTE_VOLUME_BUDGET * 3 {
        past_volume_pace(&mut app);
        let sent = app.remote_volume_request;
        app.set_volume(23 + u8::try_from(step).unwrap(), false);
        let request = app.remote_volume_request;
        if request != sent {
            answer_remote_volume(&mut app, request, Ok(()));
        }
    }
    let drag_writes = app.remote_volume_request - start;
    assert_eq!(drag_writes, REMOTE_VOLUME_BUDGET as u64);

    // The release is never held back.
    app.set_volume(90, true);
    assert_eq!(app.remote_volume_request, start + drag_writes + 1);
    assert_eq!(app.pending_remote_volume.as_ref().unwrap().percent, 90);
    let release = app.remote_volume_request;
    answer_remote_volume(&mut app, release, Ok(()));

    // Half a minute on, a drag writes again.
    for sent in &mut app.remote_volume_writes {
        *sent -= REMOTE_VOLUME_WINDOW;
    }
    past_volume_pace(&mut app);
    app.set_volume(70, false);
    assert_eq!(app.remote_volume_request, start + drag_writes + 2);

    // A refused write stops the drag's writes for a while, not the
    // release, which goes out at once: the refusal ended the write it
    // would have waited behind.
    let refused = app.remote_volume_request;
    answer_remote_volume(&mut app, refused, Err(crate::api::ApiError::RateLimited));
    past_volume_pace(&mut app);
    app.set_volume(60, false);
    assert_eq!(app.remote_volume_request, start + drag_writes + 2);
    assert!(app.queued_remote_volume.is_none());
    app.set_volume(55, true);
    assert_eq!(app.remote_volume_request, start + drag_writes + 3);
    assert!(app.queued_remote_volume.is_none());
    assert_eq!(app.pending_remote_volume.as_ref().unwrap().percent, 55);
    app.backend.shutdown();
}

/// Reading playback after every step would spend the Web API requests
/// that writing over Connect saves.
#[test]
fn a_volume_drag_reads_playback_once_it_pauses() {
    let mut app = connect_volume_app();
    app.remote_poll_wanted = false;
    app.remote_recheck_at = None;
    app.set_volume(41, false);
    let step = app.remote_volume_request;
    answer_remote_volume(&mut app, step, Ok(()));
    assert!(!app.remote_poll_wanted);
    assert!(app.remote_recheck_at.is_some());
    app.set_volume(45, true);
    let release = app.remote_volume_request;
    answer_remote_volume(&mut app, release, Ok(()));
    assert!(app.remote_poll_wanted);
    app.backend.shutdown();
}

/// The Sonos playback just left does not lend its pace to the phone
/// chosen instead, whose volume goes through the Web API.
#[test]
fn a_volume_drag_after_leaving_a_sonos_waits_for_the_release() {
    let mut app = connect_volume_app();
    app.selected_device = Some("phone".into());
    app.devices.push(Device {
        id: Some("phone".into()),
        volume_percent: Some(30),
        supports_volume: Some(true),
        ..Default::default()
    });
    assert_eq!(app.target(), Target::Remote(Some("phone".into())));
    let request = app.remote_volume_request;
    app.set_volume(41, false);
    assert_eq!(app.remote_volume_request, request);
    app.backend.shutdown();
}

#[test]
fn a_volume_drag_on_a_web_api_device_waits_for_the_release() {
    let mut app = connect_volume_app();
    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.is_restricted = false;
    let request = app.remote_volume_request;
    app.set_volume(41, false);
    assert_eq!(app.remote_volume_request, request);
    app.set_volume(45, true);
    app.set_volume(47, true);
    // Each release goes out at once, as before.
    assert_eq!(app.remote_volume_request, request + 2);
    app.backend.shutdown();
}

/// The player bar's slider hands the drag to `set_volume`, which decides
/// what reaches a remote device; held down, it already moves Soloist.
#[test]
fn dragging_the_volume_slider_moves_our_own_soloist_before_the_release() {
    use egui::accesskit::Role;
    fn draw(
        ctx: &egui::Context,
        app: &mut App,
        time: u32,
        events: Vec<egui::Event>,
    ) -> egui::accesskit::TreeUpdate {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                time: Some(time as f64 / 60.0),
                events,
                ..Default::default()
            },
            |ui| app.frame_ui(ui),
        );
        output.textures_delta.clear();
        output.platform_output.accesskit_update.unwrap()
    }
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = remote_volume_app();
    app.attach(&ctx);
    app.soloist_device_id = app
        .remote
        .as_ref()
        .unwrap()
        .state
        .device
        .as_ref()
        .unwrap()
        .id
        .clone();
    draw(&ctx, &mut app, 0, vec![]);
    let tree = draw(&ctx, &mut app, 1, vec![]);
    let slider = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Slider && node.label() == Some("Volume (%)"))
        .and_then(|(_, node)| node.bounds())
        .expect("the player bar's volume slider");
    let y = ((slider.y0 + slider.y1) / 2.0) as f32;
    let at = |fraction: f64| egui::pos2((slider.x0 + slider.width() * fraction) as f32, y);
    draw(
        &ctx,
        &mut app,
        2,
        vec![
            egui::Event::PointerMoved(at(0.9)),
            egui::Event::PointerButton {
                pos: at(0.9),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    // The press itself previews the volume, so let the pace pass and see
    // the move reach Soloist too.
    app.remote_volume_sent_at = None;
    draw(&ctx, &mut app, 3, vec![egui::Event::PointerMoved(at(0.8))]);
    let pending = app.pending_remote_volume.as_ref().map(|p| p.percent);
    assert!(
        pending.is_some_and(|percent| (75..=85).contains(&percent)),
        "the held slider reached Soloist: {pending:?}"
    );
    app.backend.shutdown();
}

#[test]
fn remote_volume_waits_for_a_poll_sent_after_its_write_completes() {
    let mut app = remote_volume_app();
    app.remote.as_mut().unwrap().received_at = Instant::now() - Duration::from_secs(30);
    app.remote_poll_seq = 7;
    app.set_volume(65, true);
    let request = app.remote_volume_request;
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);

    // Neither the poll already in flight nor one sent while the write is
    // waiting on Spotify can overrule the volume chosen here.
    for seq in [7, 8] {
        report_remote_volume(&mut app, seq, Some(40));
        assert_eq!(app.now_playing().unwrap().volume_percent, 65);
        assert!(app.pending_remote_volume.is_some());
    }
    app.handle_api(ApiResponse::PlaybackState {
        seq: 8,
        result: Err(crate::api::ApiError::RateLimited),
    });
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);

    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume { request },
        result: Ok(()),
    });
    report_remote_volume(&mut app, 8, Some(40));
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);
    assert!(app.pending_remote_volume.is_some());

    report_remote_volume(&mut app, 9, Some(40));
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);
    assert!(app.pending_remote_volume.is_some());
    assert!(app.remote_recheck_at.is_some());
    // Receiving that same response again is not a second fresh poll.
    report_remote_volume(&mut app, 9, Some(40));
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);

    report_remote_volume(&mut app, 10, Some(65));
    assert!(app.pending_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);
    app.backend.shutdown();
}

#[test]
fn remote_volume_accepts_a_fresh_change_elsewhere_but_not_a_missing_value() {
    let mut app = remote_volume_app();
    app.set_volume(65, true);
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume {
            request: app.remote_volume_request,
        },
        result: Ok(()),
    });
    report_remote_volume(&mut app, 1, None);
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);
    assert!(app.pending_remote_volume.is_some());

    report_remote_volume(&mut app, 2, Some(35));
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);
    assert!(app.pending_remote_volume.is_some());
    app.pending_remote_volume.as_mut().unwrap().written_at = Some(Instant::now() - PLAYBACK_HOLD);
    report_remote_volume(&mut app, 3, Some(35));
    assert!(app.pending_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 35);
    app.backend.shutdown();
}

/// A Sonos reports its old volume for seconds after a write Spotify
/// accepted. The slider stays where it was put instead of jumping back
/// and forth, and waiting asks Spotify no more often.
#[test]
fn remote_volume_holds_through_a_device_that_reports_it_late() {
    let mut app = remote_volume_app();
    app.set_volume(65, true);
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume {
            request: app.remote_volume_request,
        },
        result: Ok(()),
    });
    report_remote_volume(&mut app, 1, Some(35));
    assert!(app.remote_recheck_at.is_some());
    app.remote_recheck_at = None;
    for seq in 2..5 {
        report_remote_volume(&mut app, seq, Some(35));
        assert_eq!(app.now_playing().unwrap().volume_percent, 65);
        assert!(app.pending_remote_volume.is_some());
    }
    assert!(app.remote_recheck_at.is_none());
    report_remote_volume(&mut app, 5, Some(65));
    assert!(app.pending_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);
    app.backend.shutdown();
}

/// The Web API reports a Sonos without an id, also one chosen here by
/// its Connect id. Its volume holds the same way.
#[test]
fn remote_volume_holds_on_a_sonos_the_web_api_reports_without_an_id() {
    let mut app = remote_volume_app();
    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.id = None;
    device.is_restricted = true;
    app.local_ready = true;
    app.selected_device = Some("sonos".into());
    assert_eq!(app.target(), Target::Remote(Some("sonos".into())));
    app.set_volume(65, true);
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume {
            request: app.remote_volume_request,
        },
        result: Ok(()),
    });
    app.handle_remote_volume("sonos", percent_to_volume(65));
    for seq in 1..4 {
        report_remote_volume(&mut app, seq, Some(35));
        assert_eq!(app.now_playing().unwrap().volume_percent, 65);
        assert!(app.pending_remote_volume.is_some());
    }
    report_remote_volume(&mut app, 4, Some(65));
    assert!(app.pending_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);
    // Playback moved on to a device the Web API names: the hold ends.
    app.set_volume(80, true);
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume {
            request: app.remote_volume_request,
        },
        result: Ok(()),
    });
    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.id = Some("phone".into());
    report_remote_volume(&mut app, 5, Some(35));
    assert!(app.pending_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 35);
    app.backend.shutdown();
}

/// Polls that leave the volume out confirm nothing, so the hold runs out
/// as usual. Once it has, a volume Spotify pushes shows at once, without
/// waiting for the next poll.
#[test]
fn remote_volume_hold_runs_out_when_polls_omit_the_volume() {
    let mut app = remote_volume_app();
    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.id = None;
    app.local_ready = true;
    app.selected_device = Some("sonos".into());
    app.set_volume(65, true);
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume {
            request: app.remote_volume_request,
        },
        result: Ok(()),
    });
    report_remote_volume(&mut app, 1, None);
    assert!(app.pending_remote_volume.is_some());
    assert_eq!(app.now_playing().unwrap().volume_percent, 65);
    app.pending_remote_volume.as_mut().unwrap().written_at = Some(Instant::now() - PLAYBACK_HOLD);
    report_remote_volume(&mut app, 2, None);
    assert!(app.pending_remote_volume.is_none());
    app.handle_remote_volume("sonos", percent_to_volume(35));
    assert_eq!(app.now_playing().unwrap().volume_percent, 35);

    app.set_volume(80, true);
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume {
            request: app.remote_volume_request,
        },
        result: Ok(()),
    });
    app.handle_remote_volume("sonos", percent_to_volume(70));
    assert_eq!(app.now_playing().unwrap().volume_percent, 80);
    app.pending_remote_volume.as_mut().unwrap().written_at = Some(Instant::now() - PLAYBACK_HOLD);
    app.handle_remote_volume("sonos", percent_to_volume(70));
    assert!(app.pending_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 70);
    app.backend.shutdown();
}

/// A Sonos turned to 1% reports 0% a moment later while it still plays.
/// A report one step off confirms the chosen level, which stays shown so
/// the slider does not slip and the icon does not read muted, until the
/// speaker reports a level set elsewhere.
#[test]
fn remote_volume_stays_where_it_was_set_when_the_speaker_reports_a_step_off() {
    let mut app = remote_volume_app();
    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.id = None;
    app.local_ready = true;
    app.selected_device = Some("sonos".into());
    app.set_volume(1, true);
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume {
            request: app.remote_volume_request,
        },
        result: Ok(()),
    });
    report_remote_volume(&mut app, 1, Some(0));
    assert!(app.pending_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 1);
    report_remote_volume(&mut app, 2, Some(0));
    app.handle_remote_volume("sonos", percent_to_volume(0));
    assert_eq!(app.now_playing().unwrap().volume_percent, 1);
    // A level set elsewhere shows as reported, by poll or by push.
    report_remote_volume(&mut app, 3, Some(30));
    assert!(app.settled_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 30);
    app.set_volume(1, true);
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume {
            request: app.remote_volume_request,
        },
        result: Ok(()),
    });
    report_remote_volume(&mut app, 4, Some(0));
    assert_eq!(app.now_playing().unwrap().volume_percent, 1);
    app.handle_remote_volume("sonos", percent_to_volume(25));
    assert!(app.settled_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 25);
    // A push a step off confirms the level as a poll does, once the
    // hold has run out with no poll to confirm it.
    app.set_volume(1, true);
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume {
            request: app.remote_volume_request,
        },
        result: Ok(()),
    });
    app.pending_remote_volume.as_mut().unwrap().written_at = Some(Instant::now() - PLAYBACK_HOLD);
    app.handle_remote_volume("sonos", percent_to_volume(0));
    assert!(app.pending_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 1);
    // A push from another speaker, while the Web API names none, shows
    // that speaker's own level.
    app.handle_remote_volume("kitchen", percent_to_volume(0));
    assert!(app.settled_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 0);
    app.backend.shutdown();
}

#[test]
fn remote_volume_slider_and_relative_adjustments_keep_the_pending_level() {
    fn slider_value(ctx: &egui::Context, app: &mut App) -> u8 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                ..Default::default()
            },
            |ui| crate::ui::player_bar::show(app, ui),
        );
        output.textures_delta.clear();
        output
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Volume (%)"))
            .expect("player-bar volume slider")
            .1
            .numeric_value()
            .unwrap()
            .round() as u8
    }

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = remote_volume_app();
    app.attach(&ctx);
    slider_value(&ctx, &mut app);
    assert_eq!(slider_value(&ctx, &mut app), 40);
    app.set_volume(65, true);
    report_remote_volume(&mut app, 1, Some(40));
    assert_eq!(slider_value(&ctx, &mut app), 65);

    app.apply(Action::VolumeBy(-5), &ctx);
    assert_eq!(slider_value(&ctx, &mut app), 60);
    app.apply(Action::ToggleMute, &ctx);
    assert_eq!(slider_value(&ctx, &mut app), 0);
    app.apply(Action::ToggleMute, &ctx);
    assert_eq!(slider_value(&ctx, &mut app), 60);
    app.backend.shutdown();
}

#[test]
fn remote_volume_ignores_old_write_results_and_unrelated_failures() {
    for old_result in [Ok(()), Err(crate::api::ApiError::RateLimited)] {
        let mut app = remote_volume_app();
        app.set_volume(50, true);
        let old_request = app.remote_volume_request;
        app.set_volume(65, true);
        let request = app.remote_volume_request;
        app.handle_api(ApiResponse::Remote {
            action: RemoteAction::Volume {
                request: old_request,
            },
            result: old_result,
        });
        report_remote_volume(&mut app, 1, Some(50));
        assert_eq!(app.now_playing().unwrap().volume_percent, 65);
        assert!(
            app.pending_remote_volume
                .as_ref()
                .unwrap()
                .after_poll
                .is_none()
        );
        assert!(
            app.toasts.is_empty(),
            "an old write must not report a new failure"
        );

        app.handle_api(ApiResponse::Remote {
            action: RemoteAction::Seek,
            result: Err(crate::api::ApiError::RateLimited),
        });
        assert_eq!(app.now_playing().unwrap().volume_percent, 65);

        app.handle_api(ApiResponse::Remote {
            action: RemoteAction::Volume { request },
            result: Err(crate::api::ApiError::Network("offline".into())),
        });
        assert!(app.pending_remote_volume.is_none());
        assert_eq!(app.now_playing().unwrap().volume_percent, 50);
        assert!(
            app.toasts
                .last()
                .unwrap()
                .message
                .contains("Couldn't change the volume")
        );
        app.backend.shutdown();
    }
}

#[test]
fn remote_volume_is_cleared_when_transferring_or_signing_out() {
    for destination in ["phone", "this-computer", "sign-out"] {
        let mut app = remote_volume_app();
        app.local_device_id = Some("this-computer".into());
        app.set_volume(65, true);
        let request = app.remote_volume_request;
        match destination {
            "sign-out" => app.reset_data(),
            _ => app.transfer(destination.into()),
        }
        assert!(app.pending_remote_volume.is_none());
        app.handle_api(ApiResponse::Remote {
            action: RemoteAction::Volume { request },
            result: Ok(()),
        });
        assert!(
            app.pending_remote_volume.is_none(),
            "a late reply cannot restore it"
        );
        app.backend.shutdown();
    }
}

#[test]
fn remote_volume_does_not_follow_playback_to_another_device() {
    let mut app = remote_volume_app();
    app.set_volume(65, true);
    let request = app.remote_volume_request;
    app.remote
        .as_mut()
        .unwrap()
        .state
        .device
        .as_mut()
        .unwrap()
        .id = Some("phone".into());
    assert_eq!(app.now_playing().unwrap().volume_percent, 40);

    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume { request },
        result: Ok(()),
    });
    report_remote_volume(&mut app, 1, Some(25));
    assert!(app.pending_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 25);
    app.backend.shutdown();
}

#[test]
fn remote_volume_is_cleared_when_fresh_playback_is_empty() {
    let mut app = remote_volume_app();
    app.set_volume(65, true);
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Volume {
            request: app.remote_volume_request,
        },
        result: Ok(()),
    });
    app.remote_poll_seq = 1;
    app.handle_api(ApiResponse::PlaybackState {
        seq: 1,
        result: Ok(None),
    });
    assert!(app.pending_remote_volume.is_none());
    app.backend.shutdown();
}

/// A remote device that refuses volume changes, such as a phone playing
/// over Bluetooth, gets no volume request: Spotify would only answer
/// with an error (#627).
#[test]
fn a_remote_device_without_volume_control_is_not_asked_to_change_it() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.local_ready = false;
    app.frame_now = None;
    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.supports_volume = Some(false);
    device.volume_percent = Some(40);
    assert!(matches!(app.target(), Target::Remote(_)));
    assert!(!app.can_set_volume());
    assert!(!app.now_playing().unwrap().can_set_volume);

    app.apply(Action::SetVolume(10), &ctx);
    app.apply(Action::VolumeBy(-5), &ctx);
    app.apply(Action::ToggleMute, &ctx);
    assert!(app.pending_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 40);

    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.supports_volume = None;
    assert!(app.can_set_volume());
    app.apply(Action::SetVolume(10), &ctx);
    assert_eq!(app.pending_remote_volume.as_ref().unwrap().percent, 10);
    app.backend.shutdown();
}

/// A volume turned on the speaker itself shows as Spotify pushes it,
/// without a poll, and a poll already on its way cannot undo it. A
/// volume set here and not yet confirmed still wins.
#[test]
fn a_pushed_volume_shows_at_once_and_outlasts_a_late_poll() {
    let ctx = egui::Context::default();
    let mut app = headless_app();
    app.attach(&ctx);
    crate::demo::populate(&mut app);
    app.local_ready = false;
    app.frame_now = None;
    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.id = None;
    device.is_restricted = true;
    device.volume_percent = Some(40);
    assert!(matches!(app.target(), Target::Remote(_)));

    app.handle_remote_volume("sonos", percent_to_volume(55));
    assert_eq!(app.now_playing().unwrap().volume_percent, 55);

    // Unknown and matching identified snapshots from a poll sent before
    // the push keep the pushed volume.
    for id in [None, Some("sonos")] {
        let mut state = app.remote.as_ref().unwrap().state.clone();
        let device = state.device.as_mut().unwrap();
        device.id = id.map(str::to_owned);
        device.volume_percent = Some(40);
        app.handle_api(ApiResponse::PlaybackState {
            seq: app.remote_poll_seq,
            result: Ok(Some(state)),
        });
        assert!(app.pushed_remote_volume.is_some());
        assert_eq!(app.now_playing().unwrap().volume_percent, 55);
    }

    app.pending_remote_volume = Some(PendingRemoteVolume {
        percent: 20,
        device_id: Some("sonos".into()),
        request: 1,
        settle: true,
        after_poll: None,
        mismatches: 0,
        written_at: None,
    });
    app.handle_remote_volume("sonos", percent_to_volume(60));
    assert_eq!(
        app.now_playing().unwrap().volume_percent,
        20,
        "a volume set here and not yet confirmed"
    );
    app.pending_remote_volume = None;
    assert_eq!(app.now_playing().unwrap().volume_percent, 60);

    // A poll sent after the push read the newer volume.
    app.remote_poll_seq += 1;
    let mut state = app.remote.as_ref().unwrap().state.clone();
    state.device.as_mut().unwrap().volume_percent = Some(45);
    app.handle_api(ApiResponse::PlaybackState {
        seq: app.remote_poll_seq,
        result: Ok(Some(state)),
    });
    assert_eq!(app.now_playing().unwrap().volume_percent, 45);

    app.handle_remote_volume("sonos", percent_to_volume(60));
    let mut state = app.remote.as_ref().unwrap().state.clone();
    let device = state.device.as_mut().unwrap();
    device.id = Some("phone".into());
    device.volume_percent = Some(40);
    app.handle_api(ApiResponse::PlaybackState {
        seq: app.remote_poll_seq,
        result: Ok(Some(state)),
    });
    assert!(app.pushed_remote_volume.is_none());
    assert_eq!(app.now_playing().unwrap().volume_percent, 40);
    let device = app.remote.as_mut().unwrap().state.device.as_mut().unwrap();
    device.volume_percent = Some(40);
    app.handle_remote_volume("sonos", percent_to_volume(70));
    assert_eq!(
        app.now_playing().unwrap().volume_percent,
        40,
        "a push about another device than the one shown"
    );
    app.backend.shutdown();
}

fn snapshot_at(percent: u8) -> LocalState {
    LocalState {
        volume: percent_to_volume(percent),
        ..LocalState::default()
    }
}

#[test]
fn a_volume_set_here_is_saved_immediately() {
    let mut app = headless_app();
    app.set_volume(80, true);
    assert_eq!(volume_to_percent(app.settings.volume), 80);
    assert!(app.settings_dirty);
}

#[test]
fn a_stale_engine_snapshot_does_not_pull_the_volume_back() {
    let mut app = headless_app();
    app.set_volume(80, true);

    // The engine reports `VolumeChanged` asynchronously, so its next
    // snapshot still carries the volume from before the change.
    app.handle_local(snapshot_at(20));
    assert_eq!(volume_to_percent(app.local.volume), 80);
    assert_eq!(volume_to_percent(app.settings.volume), 80);

    // Once it has caught up, its snapshots are trusted again.
    app.handle_local(snapshot_at(80));
    assert_eq!(volume_to_percent(app.local.volume), 80);
}

#[test]
fn a_volume_changed_outside_the_app_is_adopted() {
    let mut app = headless_app();
    app.handle_local(snapshot_at(35));
    assert_eq!(volume_to_percent(app.local.volume), 35);
    assert_eq!(volume_to_percent(app.settings.volume), 35);
}

#[test]
fn an_idle_sonos_selection_survives_spotifys_device_list() {
    let mut app = headless_app();
    app.receivers = vec![crate::zeroconf::Receiver {
        name: "Office".into(),
        device_id: Some("office".into()),
        address: "192.168.1.10".parse().unwrap(),
        port: 1400,
        path: "/spotifyzc".into(),
        cast: false,
    }];
    app.selected_device = Some("office".into());
    app.handle_api(ApiResponse::Devices(Ok(Vec::new())));
    assert_eq!(app.selected_device.as_deref(), Some("office"));
    app.selected_device = Some("departed-phone".into());
    app.handle_api(ApiResponse::Devices(Ok(Vec::new())));
    assert_eq!(app.selected_device, None);
    app.backend.shutdown();
}
