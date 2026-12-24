use super::*;
use crate::session_reads::Failure;

/// Queued Shared and session work must not delay a Personal background read.
#[tokio::test]
async fn shared_and_session_saturation_do_not_block_personal_background_reads() {
    let api = ApiGateway::new(
        crate::http::plain_client(),
        Arc::new(NetActivity::default()),
    );
    for source in [ApiSource::Shared, ApiSource::Personal] {
        api.set_state(
            source,
            SessionState::Ready {
                account: AccountId::new("test-account"),
            },
        );
    }
    let shared = api.client_for(Operation::PlaylistLibrary).await.unwrap();
    let mut held_shared = Vec::new();
    for _ in 0..4 {
        held_shared.push(shared.background_permit().await.unwrap());
    }
    let background_session = tokio::sync::Semaphore::new(4);
    let _held_session = background_session.acquire_many(4).await.unwrap();
    let (response, expired) = tokio::time::timeout(
        Duration::from_secs(1),
        handle(
            &api,
            &crate::made_for_you::MadeForYou::new(crate::http::Http::default()),
            &crate::new_releases::NewReleases::new(crate::http::Http::default()),
            &crate::sonos::Controller::default(),
            None,
            &background_session,
            ApiRequest::TopArtists { generation: 7 },
        ),
    )
    .await
    .expect("a personal background read must reach its own client");
    assert!(matches!(
        response,
        ApiResponse::TopArtists {
            generation: 7,
            result: Err(ApiError::NotSignedIn)
        }
    ));
    assert!(expired.is_empty());
}

/// Related artists are read over the session first, and a session error
/// keeps the Web API fallback.
#[test]
fn related_artists_can_bypass_the_shared_web_api() {
    let api = ApiGateway::new(
        crate::http::plain_client(),
        Arc::new(NetActivity::default()),
    );
    let request = ApiRequest::RelatedArtists {
        id: "artist1".into(),
    };
    assert!(
        api.session_serves(operation_for(&api, &request)),
        "a playback session must serve related artists before Shared quota"
    );
    assert!(
        session_read(&request).is_some(),
        "the eligible request needs a real session read"
    );
    assert_eq!(operation_for(&api, &request), Operation::RelatedArtists);
    assert_eq!(
        session_read(&request),
        Some(SessionRead::RelatedArtists { id: "artist1" })
    );
    assert!(matches!(
        session_response(&request, SessionAnswer::RelatedArtists(Ok(Vec::new()))),
        Some(ApiResponse::RelatedArtists { id, result: Ok(artists) })
            if id == "artist1" && artists.is_empty()
    ));
    assert!(
        settle(Err::<Vec<Artist>, Failure>(Failure::Retry(
            anyhow::anyhow!("private read unavailable")
        )))
        .is_none(),
        "a transient session error must retain Web API fallback"
    );
}

/// Popular-track responses retain artist identity and the existing fallback/error policy.
#[test]
fn popular_tracks_keep_the_requested_artist_and_existing_failure_policy() {
    let api = ApiGateway::new(
        crate::http::plain_client(),
        Arc::new(NetActivity::default()),
    );
    let request = ApiRequest::ArtistTopTracks {
        id: "artist1".into(),
        generation: 42,
    };
    assert_eq!(operation_for(&api, &request), Operation::ArtistTopTracks);
    assert_eq!(
        session_read(&request),
        Some(SessionRead::ArtistTop { id: "artist1" })
    );
    assert!(
        matches!(session_response(&request, SessionAnswer::ArtistTop(Ok(Vec::new()))),
            Some(ApiResponse::ArtistTopTracks { id, generation: 42, result: Ok(tracks) }) if id == "artist1" && tracks.is_empty())
    );
    let transient = settle(Err::<Vec<Track>, Failure>(Failure::Retry(anyhow::anyhow!(
        "connection lost"
    ))));
    assert!(
        transient.is_none(),
        "transient failures retain Web API fallback"
    );
    let refused = settle(Err::<Vec<Track>, Failure>(Failure::Definitive(
        ApiError::Status {
            status: 403,
            message: "Forbidden".into(),
        },
    )))
    .unwrap();
    assert!(matches!(
        session_response(&request, SessionAnswer::ArtistTop(refused)),
        Some(ApiResponse::ArtistTopTracks {
            generation: 42,
            result: Err(ApiError::Status { status: 403, .. }),
            ..
        })
    ));
}

/// The session reads the library whole, so its answer to any page of a
/// load is the whole list from the top, with nothing after it (#698).
#[test]
fn the_session_answers_any_library_page_with_the_whole_list() {
    let listed = |id: &str| Playlist {
        id: id.into(),
        ..Playlist::default()
    };
    for offset in [0, 50] {
        let request = ApiRequest::MyPlaylists {
            offset,
            generation: 7,
        };
        assert_eq!(session_read(&request), Some(SessionRead::Library));
        let answer = SessionAnswer::Library(Ok(vec![listed("a"), listed("b")]));
        let Some(ApiResponse::MyPlaylists {
            offset: 0,
            generation: 7,
            result: Ok(page),
        }) = session_response(&request, answer)
        else {
            panic!("expected the whole library from the top");
        };
        assert_eq!(page.items.len(), 2);
        assert_eq!((page.total, page.next_offset()), (2, None));
    }
}

/// The session answers only for the account the Web API verified.
#[test]
fn the_session_answers_only_for_the_web_apis_account() {
    let alice = AccountId::new("alice");
    assert!(same_account("alice", Some(&alice)));
    assert!(!same_account("bob", Some(&alice)));
    assert!(!same_account("alice", None), "nothing verified yet");
}

/// A header read, a page of rows or a sample at the request's offset,
/// and nothing else: a duplicate check shares the rows' operation but
/// stays with the Web API.
#[test]
fn a_request_asks_the_session_for_a_header_or_a_page_or_nothing() {
    let playlist = ApiRequest::Playlist {
        id: "pl1".into(),
        generation: 1,
    };
    assert_eq!(
        session_read(&playlist),
        Some(SessionRead::Header { id: "pl1" })
    );
    let items = ApiRequest::PlaylistItems {
        id: "pl1".into(),
        offset: 150,
        generation: 1,
        bulk: false,
    };
    assert_eq!(
        session_read(&items),
        Some(SessionRead::Rows {
            id: "pl1",
            offset: 150
        })
    );
    let sample = ApiRequest::PlaylistSample {
        id: "pl1".into(),
        offset: 150,
        generation: 1,
    };
    assert_eq!(
        session_read(&sample),
        Some(SessionRead::Sample {
            id: "pl1",
            offset: 150
        })
    );
    let duplicates = ApiRequest::CheckPlaylistDuplicates {
        playlist_id: "pl1".into(),
        playlist_name: "Mine".into(),
        items: Vec::new(),
        position: None,
    };
    assert_eq!(session_read(&duplicates), None);
    assert_eq!(session_read(&ApiRequest::Me), None);
    // The session has no mosaic to give, so a cover read is the Web API's.
    for from_library in [false, true] {
        assert_eq!(
            session_read(&ApiRequest::PlaylistCover {
                id: "pl1".into(),
                from_library
            }),
            None
        );
    }
}

/// A session answer reaches the app as the Web API's would: a value, a
/// final refusal, or nothing, so the Web API is asked instead.
#[test]
fn a_session_answer_settles_like_a_web_api_one() {
    assert!(matches!(settle(Ok::<u8, Failure>(7)), Some(Ok(7))));
    let refused = settle(Err::<u8, Failure>(Failure::Definitive(ApiError::Status {
        status: 403,
        message: "Forbidden".into(),
    })));
    assert!(matches!(
        refused,
        Some(Err(ApiError::Status { status: 403, .. }))
    ));
    let dropped = settle(Err::<u8, Failure>(Failure::Retry(anyhow::anyhow!("gone"))));
    assert!(dropped.is_none(), "the Web API gets its turn");
}

/// The response carries the request's own id, offset, and generation;
/// the app drops an answer whose generation is not the page's.
#[test]
fn a_session_answer_carries_the_requests_identity() {
    let rows = || SessionAnswer::Rows(Ok(Page::default()));
    let header = || SessionAnswer::Header(Box::new(Ok(Playlist::default())));
    let items = ApiRequest::PlaylistItems {
        id: "pl1".into(),
        offset: 150,
        generation: 7,
        bulk: false,
    };
    assert!(matches!(
        session_response(&items, rows()),
        Some(ApiResponse::PlaylistItems { id, offset: 150, generation: 7, result: Ok(_) }) if id == "pl1"
    ));
    let sample = ApiRequest::PlaylistSample {
        id: "pl1".into(),
        offset: 150,
        generation: 7,
    };
    assert!(matches!(
        session_response(&sample, rows()),
        Some(ApiResponse::PlaylistSample { id, generation: 7, result: Ok(_) }) if id == "pl1"
    ));
    let playlist = ApiRequest::Playlist {
        id: "pl1".into(),
        generation: 7,
    };
    assert!(matches!(
        session_response(&playlist, header()),
        Some(ApiResponse::Playlist { id, generation: 7, result: Ok(_) }) if id == "pl1"
    ));
    assert!(
        session_response(&playlist, rows()).is_none(),
        "rows are no header"
    );
    assert!(
        session_response(&ApiRequest::Me, header()).is_none(),
        "nothing else is served here"
    );
}
