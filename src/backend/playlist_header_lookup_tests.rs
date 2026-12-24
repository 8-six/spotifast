use super::PlaylistHeaderLookup;

/// Blank library playlists are read one at a time: a batch that arrives
/// while a read runs waits behind it rather than starting a second read
/// beside it, and a playlist already waiting or being read is not queued
/// twice.
#[test]
fn playlist_headers_are_read_one_at_a_time() {
    let mut lookup = PlaylistHeaderLookup::default();
    lookup.enqueue(vec!["first".into(), "second".into()]);
    let first = lookup.next(1).expect("first read");
    assert_eq!(first.id, "first");
    assert_eq!(lookup.next(1), None, "one read at a time");

    lookup.enqueue(vec!["first".into(), "second".into(), "third".into()]);
    assert_eq!(lookup.pending, ["second", "third"]);
    assert_eq!(lookup.next(1), None, "a later batch waits too");

    assert!(lookup.finish(&first));
    assert_eq!(
        lookup.next(1).map(|request| request.id).as_deref(),
        Some("second")
    );
}

/// A read still running when the engine is replaced goes back to the
/// front of the queue for the new engine, and the retired engine's
/// answer is ignored rather than finishing the new read.
#[test]
fn a_playlist_header_read_on_a_retired_engine_is_read_again() {
    let mut lookup = PlaylistHeaderLookup::default();
    lookup.enqueue(vec!["active".into(), "waiting".into()]);
    let retired = lookup.next(1).expect("read on the old engine");

    lookup.requeue_active_for_new_engine();
    assert_eq!(lookup.pending, ["active", "waiting"]);

    let replacement = lookup.next(1).expect("read on the new engine");
    assert_eq!(replacement.id, "active");
    assert_ne!(retired.engine_generation, replacement.engine_generation);
    assert!(!lookup.finish(&retired), "the retired answer is ignored");
    assert!(lookup.finish(&replacement));
}

#[test]
fn clearing_engine_work_drops_waiting_playlist_headers() {
    let mut lookup = PlaylistHeaderLookup::default();
    lookup.enqueue(vec!["active".into(), "waiting".into()]);
    let active = lookup.next(1).expect("read before sign-out");

    lookup.clear_engine_work();

    assert!(lookup.active.is_none());
    assert!(lookup.pending.is_empty());
    assert!(!lookup.finish(&active));
}
