use super::*;
use crate::app::testing::*;

/// A pick reaches the registration at once and shows meanwhile; a pick
/// made while the system answers waits for that answer, so two changes
/// never race; the system's answer then is what the row shows.
#[test]
fn start_with_computer_picks_are_sent_one_at_a_time() {
    use crate::backend::AutostartRequest;
    use fastframe_autostart::{Start, State};
    let mut app = test_app("autostart-picks");
    let ctx = egui::Context::default();
    app.autostart = Some(State::Off);
    app.apply(Action::SetStartWithComputer(Some(Start::Hidden)), &ctx);
    assert_eq!(
        app.start_with_computer(),
        Some(Start::Hidden),
        "shown at once"
    );
    app.apply(Action::SetStartWithComputer(Some(Start::Window)), &ctx);
    assert_eq!(app.start_with_computer(), Some(Start::Window));
    assert_eq!(
        app.autostart_sent,
        [AutostartRequest::Set(Some(Start::Hidden))],
        "the second waits for the first"
    );
    app.on_autostart(
        AutostartRequest::Set(Some(Start::Hidden)),
        Ok(State::On(Start::Hidden)),
    );
    assert_eq!(
        app.start_with_computer(),
        Some(Start::Window),
        "the newer pick still shows"
    );
    assert_eq!(
        app.autostart_sent.last(),
        Some(&AutostartRequest::Set(Some(Start::Window)))
    );
    app.on_autostart(
        AutostartRequest::Set(Some(Start::Window)),
        Ok(State::On(Start::Window)),
    );
    assert_eq!(app.autostart_wanted, None);
    assert_eq!(app.start_with_computer(), Some(Start::Window));
    assert_eq!(app.autostart_sent.len(), 2);
    // Opening Settings reads the system again, for changes made there.
    app.refresh_autostart();
    assert_eq!(app.autostart_sent.last(), Some(&AutostartRequest::Read));
    app.on_autostart(AutostartRequest::Read, Ok(State::Off));
    assert_eq!(app.start_with_computer(), None);
    app.backend.shutdown();
}

/// A refusal (the Flatpak portal, a missing agent) puts back what the
/// system has and says so.
#[test]
fn a_failed_start_with_computer_shows_the_systems_state_again() {
    use crate::backend::AutostartRequest;
    use fastframe_autostart::{Start, State};
    let mut app = test_app("autostart-failure");
    let ctx = egui::Context::default();
    app.autostart = Some(State::Off);
    app.apply(Action::SetStartWithComputer(Some(Start::Window)), &ctx);
    app.on_autostart(
        AutostartRequest::Set(Some(Start::Window)),
        Err("not allowed".into()),
    );
    assert_eq!(app.start_with_computer(), None);
    assert_eq!(app.autostart_sent.last(), Some(&AutostartRequest::Read));
    assert!(
        app.toasts
            .iter()
            .any(|toast| toast.message.contains("starts with your computer"))
    );
    app.backend.shutdown();
}
