use super::AlbumTypeLookup;

#[test]
fn signed_out_requests_are_dropped_and_valid_pending_work_is_deduplicated() {
    let mut lookup = AlbumTypeLookup::default();
    lookup.enqueue(false, None, vec!["signed-out".into()]);
    assert!(lookup.pending.is_empty());

    lookup.enqueue(
        true,
        None,
        vec!["first".into(), "first".into(), "second".into()],
    );
    assert_eq!(lookup.pending.len(), 2);

    let first = lookup.next().expect("first batch when an engine appears");
    assert_eq!(first.uris, ["first", "second"], "one read asks for both");
    lookup.enqueue(true, None, vec!["third".into()]);
    assert!(lookup.next().is_none(), "only one batch may be active");
    assert!(lookup.finish(&first));
    assert_eq!(lookup.next().expect("remaining request").uris, ["third"]);
}

#[test]
fn results_from_a_signed_out_session_are_rejected_after_a_new_session_starts() {
    let mut lookup = AlbumTypeLookup::default();
    lookup.enqueue(true, None, vec!["old".into()]);
    let old = lookup.next().expect("old session request");

    lookup.reset_session();
    assert!(!lookup.finish(&old));
    lookup.enqueue(false, None, vec!["after-logout".into()]);
    assert!(lookup.pending.is_empty());

    lookup.enqueue(true, None, vec!["new".into()]);
    let new = lookup.next().expect("new session request");
    assert_ne!(old.session_generation, new.session_generation);
    assert!(!lookup.finish(&old));
    assert!(lookup.finish(&new));
}

#[test]
fn reconnect_requeues_active_work_for_the_new_engine() {
    let mut lookup = AlbumTypeLookup::default();
    lookup.enqueue(true, None, vec!["active".into(), "waiting".into()]);
    let retired = lookup.next().expect("retired engine request");

    lookup.requeue_active_for_new_engine();
    assert_eq!(lookup.pending.front().map(String::as_str), Some("active"));

    lookup.enqueue(true, None, vec!["active".into()]);
    assert_eq!(lookup.pending.len(), 2, "external duplicates stay ignored");

    let replacement = lookup.next().expect("new engine request");
    assert_eq!(replacement.uris, ["active", "waiting"], "requeued in order");
    assert_eq!(retired.session_generation, replacement.session_generation);
    assert_ne!(retired.engine_generation, replacement.engine_generation);
    assert!(!lookup.finish(&retired));
    assert_eq!(lookup.active.as_ref(), Some(&replacement));
    assert!(lookup.finish(&replacement));
    assert!(lookup.next().is_none());
}

/// A batch takes at most `ALBUM_TYPE_BATCH` albums, and albums asked for
/// while a batch runs queue for the next one instead of being dropped.
#[test]
fn batches_are_bounded_and_work_queues_behind_a_running_batch() {
    let mut lookup = AlbumTypeLookup::default();
    let albums = |range: std::ops::Range<usize>| {
        range
            .map(|index| format!("spotify:album:{index}"))
            .collect()
    };
    let batch = super::ALBUM_TYPE_BATCH;
    lookup.enqueue(true, None, albums(0..batch + 10));
    let running = lookup.next().expect("a full batch");
    assert_eq!(running.uris, albums(0..batch) as Vec<String>);

    lookup.enqueue(true, None, albums(1000..1010));
    assert_eq!(lookup.pending.len(), 20, "queued while the batch runs");
    assert!(lookup.finish(&running));
    let next = lookup.next().expect("the next batch");
    assert_eq!(next.uris.len(), 20);
    assert_eq!(next.uris[0], format!("spotify:album:{batch}"), "in order");

    lookup.enqueue(
        true,
        None,
        albums(2000..2000 + super::MAX_PENDING_ALBUM_TYPES + 5),
    );
    assert_eq!(
        lookup.pending.len(),
        super::MAX_PENDING_ALBUM_TYPES,
        "bounded"
    );
}

/// One batched answer becomes one result per asked album, in order: an
/// album the answer left out is unavailable, and a failed read fails
/// every album it asked for.
#[test]
fn a_batched_answer_types_each_album() {
    let asked = || vec!["ep".to_string(), "single".into(), "gone".into()];
    let answer =
        std::collections::HashMap::from([("ep".to_string(), true), ("single".into(), false)]);
    let results = super::album_type_results(asked(), Ok(answer));
    assert_eq!(
        results,
        [
            ("ep".to_string(), Ok(true)),
            ("single".into(), Ok(false)),
            ("gone".into(), Err("album metadata unavailable".into())),
        ]
    );
    let failed = super::album_type_results(asked(), Err("album metadata timed out".into()));
    assert!(failed.iter().all(|(_, result)| {
        result
            .as_ref()
            .is_err_and(|e| e == "album metadata timed out")
    }));
}

#[test]
fn completed_failures_remain_terminal_for_the_session() {
    let mut lookup = AlbumTypeLookup::default();

    for uri in ["error", "timeout"] {
        lookup.enqueue(true, None, vec![uri.into()]);
        let request = lookup.next().expect("request before failure");
        assert!(lookup.finish(&request));

        lookup.enqueue(true, None, vec![uri.into()]);
        assert!(lookup.pending.is_empty(), "failed request must not retry");
    }
}

#[test]
fn non_premium_status_clears_and_invalidates_all_engine_work() {
    let mut lookup = AlbumTypeLookup::default();
    lookup.enqueue(true, None, vec!["active".into(), "pending".into()]);
    let active = lookup.next().expect("request before account check");
    let session_generation = lookup.session_generation;

    lookup.clear_engine_work();

    assert_eq!(lookup.session_generation, session_generation);
    assert_ne!(lookup.engine_generation, active.engine_generation);
    assert!(lookup.active.is_none());
    assert!(lookup.pending.is_empty());
    assert!(lookup.seen.is_empty());
    assert!(!lookup.finish(&active));

    lookup.enqueue(true, Some(false), vec!["after-check".into()]);
    assert!(lookup.pending.is_empty());
    assert!(lookup.seen.is_empty());
}

#[test]
fn unknown_and_premium_accounts_accept_album_type_work() {
    let mut lookup = AlbumTypeLookup::default();

    lookup.enqueue(true, None, vec!["unknown".into()]);
    let unknown = lookup.next().expect("unknown account request");
    assert_eq!(unknown.uris, ["unknown"]);
    assert!(lookup.finish(&unknown));

    lookup.enqueue(true, Some(true), vec!["premium".into()]);
    let premium = lookup.next().expect("premium account request");
    assert_eq!(premium.uris, ["premium"]);
    assert!(lookup.finish(&premium));
}
