use super::*;
use crate::app::testing::*;

/// The streaming session carries no cover for a playlist without one
/// of its own, where the Web API composes a mosaic; the library list
/// holds that mosaic, in whichever order the answers arrive.
#[test]
fn a_header_without_a_cover_takes_the_library_lists() {
    let cover = |url: &str| {
        vec![Image {
            url: url.into(),
            width: Some(640),
            height: Some(640),
        }]
    };
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.library.playlists = Loadable::Loaded(vec![Playlist {
        id: "pl1".into(),
        images: cover("https://mosaic.scdn.co/640/pl1"),
        ..Playlist::default()
    }]);
    for id in ["pl1", "pl2", "pl3"] {
        app.playlist_pages.insert(
            id.into(),
            PlaylistPage {
                generation: 1,
                ..Default::default()
            },
        );
    }
    let header = |id: &str, images: Vec<Image>| ApiResponse::Playlist {
        id: id.into(),
        generation: 1,
        result: Ok(Playlist {
            id: id.into(),
            images,
            ..Playlist::default()
        }),
    };
    let shown = |app: &App, id: &str| {
        app.playlist_pages[id]
            .playlist
            .get()
            .unwrap()
            .images
            .iter()
            .map(|image| image.url.clone())
            .collect::<Vec<_>>()
    };
    app.handle_api(header("pl1", Vec::new()));
    app.handle_api(header("pl2", cover("https://i.scdn.co/image/own")));
    app.handle_api(header("pl3", Vec::new()));
    assert_eq!(
        shown(&app, "pl1"),
        ["https://mosaic.scdn.co/640/pl1"],
        "the library list's mosaic"
    );
    assert_eq!(
        shown(&app, "pl2"),
        ["https://i.scdn.co/image/own"],
        "a cover of its own stays"
    );
    assert!(shown(&app, "pl3").is_empty(), "nothing to take it from");

    // The list can arrive after the header: the page takes the cover
    // then, and one the header carried stays.
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(crate::api::models::Page {
            items: vec![
                Playlist {
                    id: "pl2".into(),
                    images: cover("https://mosaic.scdn.co/640/pl2"),
                    ..Playlist::default()
                },
                Playlist {
                    id: "pl3".into(),
                    images: cover("https://mosaic.scdn.co/640/pl3"),
                    ..Playlist::default()
                },
            ],
            ..Default::default()
        }),
    });
    assert_eq!(shown(&app, "pl3"), ["https://mosaic.scdn.co/640/pl3"]);
    assert_eq!(shown(&app, "pl2"), ["https://i.scdn.co/image/own"]);
}

/// A new playlist's library row takes the cover Spotify makes from
/// its first songs as soon as a read of the playlist brings it, not
/// only after a restart. A cover the row already shows stays.
#[test]
fn the_library_row_takes_a_new_playlists_first_cover() {
    let cover = |url: &str| {
        vec![Image {
            url: url.into(),
            width: Some(640),
            height: Some(640),
        }]
    };
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.library.playlists = Loadable::Loaded(vec![
        Playlist {
            id: "fresh".into(),
            ..Playlist::default()
        },
        Playlist {
            id: "old".into(),
            images: cover("https://mosaic.scdn.co/640/old"),
            ..Playlist::default()
        },
    ]);
    for id in ["fresh", "old"] {
        app.playlist_pages.insert(
            id.into(),
            PlaylistPage {
                generation: 1,
                ..Default::default()
            },
        );
    }
    let header = |id: &str, url: &str| ApiResponse::Playlist {
        id: id.into(),
        generation: 1,
        result: Ok(Playlist {
            id: id.into(),
            images: cover(url),
            ..Playlist::default()
        }),
    };
    app.handle_api(header("fresh", "https://mosaic.scdn.co/640/fresh"));
    app.handle_api(header("old", "https://mosaic.scdn.co/640/new"));
    let listed = |app: &App, id: &str| {
        app.library_entry(id)
            .unwrap()
            .images
            .iter()
            .map(|image| image.url.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(listed(&app, "fresh"), ["https://mosaic.scdn.co/640/fresh"]);
    assert_eq!(listed(&app, "old"), ["https://mosaic.scdn.co/640/old"]);
}

/// The session's header never carries the mosaic Spotify makes for a
/// playlist without a cover of its own, and a new playlist's is made a
/// moment after its songs are in. One's own playlist with songs and no
/// cover asks the Web API for it, a few times, and the page and the
/// library row take it as soon as it comes, not only after a restart.
#[test]
fn a_new_playlists_mosaic_is_asked_for_until_it_arrives() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.library.playlists = Loadable::Loaded(vec![Playlist {
        id: "fresh".into(),
        ..Playlist::default()
    }]);
    app.playlist_pages.insert(
        "fresh".into(),
        PlaylistPage {
            generation: 1,
            ..Default::default()
        },
    );
    let header = |owner: &str, songs: u32| ApiResponse::Playlist {
        id: "fresh".into(),
        generation: 1,
        result: Ok(Playlist {
            id: "fresh".into(),
            owner: crate::api::models::Owner {
                id: Some(owner.into()),
                ..Default::default()
            },
            items_count: Some(crate::api::models::TrackCount { total: songs }),
            snapshot_id: Some("written".into()),
            ..Playlist::default()
        }),
    };
    let cover = |images: Vec<Image>| ApiResponse::PlaylistCover {
        id: "fresh".into(),
        result: Ok(images),
    };
    let planned = |app: &App| app.playlist_pages["fresh"].cover_read_at.is_some();
    // As the frame that sends the planned read does.
    let send = |app: &mut App| app.playlist_pages.get_mut("fresh").unwrap().cover_read_at = None;

    // Someone else's playlist, or an empty one of one's own, has no
    // mosaic to wait for.
    app.handle_api(header("bob", 3));
    app.handle_api(header("alice", 0));
    assert!(!planned(&app));

    // One's own with songs asks, and asks again while none is made,
    // but only a few times.
    app.handle_api(header("alice", 3));
    assert!(planned(&app));
    for _ in 1..PLAYLIST_COVER_READS.len() {
        send(&mut app);
        app.handle_api(cover(Vec::new()));
        assert!(planned(&app));
    }
    send(&mut app);
    app.handle_api(cover(Vec::new()));
    assert!(!planned(&app), "the reads are spent");

    // A write here starts them over even before a fresh header arrives.
    app.library.playlists_whole = true;
    app.playlist_pages.get_mut("fresh").unwrap().pending_writes = 1;
    app.handle_api(ApiResponse::PlaylistItemsChanged {
        id: "fresh".into(),
        message: String::new(),
        added: false,
        result: Ok(Some("written".into())),
    });
    assert!(planned(&app), "no fresh header needed");
    let mut stale = header("alice", 0);
    if let ApiResponse::Playlist { result: Ok(p), .. } = &mut stale {
        p.snapshot_id = Some("before".into());
    }
    app.handle_api(stale);
    send(&mut app);
    app.receive_playlist_cover("fresh", Err(crate::api::ApiError::Network("late".into())));
    assert!(
        planned(&app),
        "a transient failure still gets the library read"
    );
    assert_eq!(app.playlist_pages["fresh"].cover_reads, 2);
    send(&mut app);
    let mosaic = "https://mosaic.scdn.co/640/fresh";
    app.handle_api(cover(vec![Image {
        url: mosaic.into(),
        width: Some(640),
        height: Some(640),
    }]));
    assert!(!planned(&app));
    let page = app.playlist_pages["fresh"].playlist.get().unwrap();
    assert_eq!(page.images[0].url, mosaic);
    assert_eq!(app.library_entry("fresh").unwrap().images[0].url, mosaic);
    let stored = app.backend.take_library_cache_stores().pop().unwrap();
    assert_eq!(stored.data[0].images[0].url, mosaic);
    app.handle_api(header("alice", 4));
    let page = &app.playlist_pages["fresh"];
    assert_eq!(page.playlist.get().unwrap().images[0].url, mosaic);
    assert!(page.cover_read_at.is_none());
}

/// A header that brings a new playlist's cover during a Library refresh
/// fills the row coming in too, so the finished refresh keeps the cover.
#[test]
fn a_cover_from_the_header_survives_a_library_refresh() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let blank = Playlist {
        id: "fresh".into(),
        uri: "spotify:playlist:fresh".into(),
        name: "Fresh".into(),
        ..Playlist::default()
    };
    app.library.playlists = Loadable::Loaded(vec![blank.clone()]);
    app.library.playlists_incoming = Some(vec![blank]);
    app.playlist_pages.insert(
        "fresh".into(),
        PlaylistPage {
            generation: 1,
            ..Default::default()
        },
    );
    let mosaic = "https://mosaic.scdn.co/640/fresh";
    app.handle_api(ApiResponse::Playlist {
        id: "fresh".into(),
        generation: 1,
        result: Ok(Playlist {
            id: "fresh".into(),
            name: "Fresh".into(),
            images: vec![Image {
                url: mosaic.into(),
                width: Some(640),
                height: Some(640),
            }],
            ..Playlist::default()
        }),
    });
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(ApiPage {
            items: Vec::new(),
            ..Default::default()
        }),
    });
    assert_eq!(app.library.playlists_incoming, None);
    assert_eq!(app.library_entry("fresh").unwrap().images[0].url, mosaic);
    app.backend.shutdown();
}

/// While a cover upload is on its way or unconfirmed, the cover a header
/// shows can be the upload's temporary copy: the row coming in keeps
/// waiting for the confirmed one.
#[test]
fn a_header_during_a_cover_upload_leaves_the_incoming_row_alone() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let blank = Playlist {
        id: "fresh".into(),
        uri: "spotify:playlist:fresh".into(),
        name: "Fresh".into(),
        ..Playlist::default()
    };
    app.library.playlists = Loadable::Loaded(vec![blank.clone()]);
    app.library.playlists_incoming = Some(vec![blank]);
    app.playlist_pages.insert(
        "fresh".into(),
        PlaylistPage {
            generation: 1,
            ..Default::default()
        },
    );
    app.cover_uploads.insert("fresh".into(), 1);
    app.handle_api(ApiResponse::Playlist {
        id: "fresh".into(),
        generation: 1,
        result: Ok(Playlist {
            id: "fresh".into(),
            name: "Fresh".into(),
            images: vec![Image {
                url: "bytes://playlist-cover-fresh".into(),
                width: Some(640),
                height: Some(640),
            }],
            ..Playlist::default()
        }),
    });
    let incoming = app.library.playlists_incoming.as_ref().unwrap();
    assert!(incoming[0].images.is_empty());
    app.backend.shutdown();
}

/// Save as playlist can finish adding songs while the Library still
/// loads. The pending Library addition shows the playlist is one's own,
/// so the confirmed add still looks for the mosaic.
#[test]
fn a_new_playlist_still_coming_into_the_library_looks_for_its_mosaic() {
    let mut app = headless_app();
    app.backend.set_offline(true);
    app.user = Some(User {
        id: "alice".into(),
        ..Default::default()
    });
    app.library
        .playlists_edits
        .push(crate::model::PlaylistEdit {
            uri: "spotify:playlist:road".into(),
            added: Some(Playlist {
                id: "road".into(),
                uri: "spotify:playlist:road".into(),
                owner: crate::api::models::Owner {
                    id: Some("alice".into()),
                    ..Default::default()
                },
                ..Playlist::default()
            }),
            settled_by: None,
        });
    app.cover_after_write("road", true);
    assert!(app.playlist_pages["road"].cover_read_at.is_some());
    app.backend.shutdown();
}

#[test]
fn reopening_cover_details_does_not_start_a_second_upload() {
    let mut app = test_app("cover-reopened-in-flight");
    app.backend.set_offline(true);
    let ctx = egui::Context::default();
    app.dialog = Some(cover_dialog(None));
    if let Some(Dialog::EditPlaylist { cover, .. }) = &mut app.dialog {
        cover.selection = Some(test_cover());
    }
    app.apply(Action::UploadPlaylistCover("pl1".into()), &ctx);
    let request = app.cover_request;
    app.apply(Action::CloseDialog, &ctx);
    app.apply(Action::ShowDialog(cover_dialog(None)), &ctx);
    // A stale action or another UI entry point cannot overlap that PUT.
    if let Some(Dialog::EditPlaylist { cover, .. }) = &mut app.dialog {
        cover.selection = Some(test_cover());
    }
    app.apply(Action::UploadPlaylistCover("pl1".into()), &ctx);
    assert_eq!(
        app.cover_request, request,
        "the first upload still owns the playlist"
    );
    let Some(Dialog::EditPlaylist { cover, .. }) = &app.dialog else {
        panic!()
    };
    assert_eq!(cover.uploading, Some(request));
    app.backend.shutdown();
}

#[test]
fn cover_picker_cancellation_and_stale_completion_preserve_the_dialog() {
    let mut app = test_app("cover-picker");
    app.dialog = Some(cover_dialog(Some(2)));
    app.cover_chosen("pl1", 1, Ok(Some(test_cover())));
    let Some(Dialog::EditPlaylist { cover, .. }) = &app.dialog else {
        panic!()
    };
    assert!(cover.selection.is_none());
    assert_eq!(cover.request, Some(2));
    app.cover_chosen("pl1", 2, Ok(None));
    let Some(Dialog::EditPlaylist { cover, .. }) = &app.dialog else {
        panic!()
    };
    assert!(cover.request.is_none());
    assert!(cover.error.is_none());
    app.dialog = None;
    app.cover_chosen("pl1", 2, Ok(Some(test_cover())));
    assert!(app.dialog.is_none());
    app.backend.shutdown();
}

#[test]
fn failed_cover_upload_preserves_preview_and_success_refreshes_library_art() {
    let mut app = test_app("cover-upload");
    app.dialog = Some(cover_dialog(None));
    let cover = test_cover();
    if let Some(Dialog::EditPlaylist { cover: draft, .. }) = &mut app.dialog {
        draft.selection = Some(cover.clone());
        draft.uploading = Some(1);
    }
    app.cover_uploads.insert("pl1".into(), 1);
    app.handle_api(ApiResponse::PlaylistCoverUploaded {
        id: "pl1".into(),
        request: 1,
        previous_urls: vec![],
        cover: cover.clone(),
        result: Err(crate::api::ApiError::Status {
            status: 403,
            message: "Forbidden".into(),
        }),
    });
    let Some(Dialog::EditPlaylist { cover: draft, .. }) = &app.dialog else {
        panic!()
    };
    assert!(draft.uploading.is_none());
    assert!(draft.selection.is_some());
    assert!(draft.error.as_ref().unwrap().contains("sign in again"));
    app.library.playlists = Loadable::Loaded(vec![Playlist {
        id: "pl1".into(),
        ..Default::default()
    }]);
    if let Some(Dialog::EditPlaylist { cover: draft, .. }) = &mut app.dialog {
        draft.uploading = Some(2);
    }
    app.cover_uploads.insert("pl1".into(), 2);
    app.handle_api(ApiResponse::PlaylistCoverUploaded {
        id: "pl1".into(),
        request: 2,
        previous_urls: vec![],
        cover: cover.clone(),
        result: Ok(()),
    });
    assert_eq!(
        app.library.playlists.get().unwrap()[0].images[0].url,
        cover.uri
    );
    assert!(app.uploaded_covers.contains_key("pl1"));
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(crate::api::models::Page {
            items: vec![Playlist {
                id: "pl1".into(),
                ..Default::default()
            }],
            ..Default::default()
        }),
    });
    assert_eq!(
        app.library.playlists.get().unwrap()[0].images[0].url,
        cover.uri,
        "lagging metadata must not undo the uploaded artwork"
    );
    let Some(Dialog::EditPlaylist { cover: draft, .. }) = &app.dialog else {
        panic!()
    };
    assert!(draft.selection.is_none());
    assert!(draft.error.is_none());
    app.backend.shutdown();
}

#[test]
fn a_late_url_from_an_earlier_upload_cannot_replace_the_new_cover() {
    let mut app = test_app("cover-lagging-earlier-upload");
    app.backend.set_offline(true);
    app.library.playlists = Loadable::Loaded(vec![Playlist {
        id: "pl1".into(),
        images: vec![Image {
            url: "original".into(),
            ..Default::default()
        }],
        ..Default::default()
    }]);
    let current = test_cover_color([20, 40, 220]);
    for request in [1, 2] {
        app.cover_uploads.insert("pl1".into(), request);
        app.handle_api(ApiResponse::PlaylistCoverUploaded {
            id: "pl1".into(),
            request,
            previous_urls: vec!["original".into()],
            cover: if request == 1 {
                test_cover()
            } else {
                current.clone()
            },
            result: Ok(()),
        });
    }
    app.handle_api(ApiResponse::MyPlaylists {
        offset: 0,
        generation: app.library.playlists_generation,
        result: Ok(crate::api::models::Page {
            items: vec![Playlist {
                id: "pl1".into(),
                images: vec![Image {
                    url: "https://art.example/earlier-upload.jpg".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }),
    });
    assert_eq!(
        app.library.playlists.get().unwrap()[0].images[0].url,
        current.uri,
        "a new URL does not establish which upload it contains"
    );
    let earlier = vec![Image {
        url: "https://art.example/earlier-upload.jpg".into(),
        ..Default::default()
    }];
    // A check started for the superseded upload cannot confirm request 2.
    app.cover_checked("pl1", 1, earlier.clone(), Ok(true));
    assert_eq!(app.uploaded_covers["pl1"].request, 2);
    let latest = vec![Image {
        url: "https://art.example/current-upload.jpg".into(),
        ..Default::default()
    }];
    let mut latest_reply = latest.clone();
    app.reconcile_playlist_cover("pl1", &mut latest_reply);
    assert_eq!(latest_reply[0].url, current.uri);
    assert_eq!(app.uploaded_covers["pl1"].checking, Some(earlier.clone()));
    assert_eq!(app.uploaded_covers["pl1"].next_images, Some(latest.clone()));
    app.cover_checked("pl1", 2, earlier, Ok(false));
    assert_eq!(app.uploaded_covers["pl1"].checking, Some(latest.clone()));
    assert_eq!(
        app.library.playlists.get().unwrap()[0].images[0].url,
        current.uri
    );
    // A failed download also preserves the preview and remains retryable.
    app.cover_checked("pl1", 2, latest.clone(), Err("offline".into()));
    assert!(app.uploaded_covers["pl1"].checking.is_none());
    app.reconcile_playlist_cover("pl1", &mut latest.clone());
    // A refresh still coming in takes the confirmed cover too.
    app.library.playlists_incoming = Some(vec![Playlist {
        id: "pl1".into(),
        ..Default::default()
    }]);
    app.cover_checked("pl1", 2, latest.clone(), Ok(true));
    assert!(!app.uploaded_covers.contains_key("pl1"));
    assert_eq!(app.library.playlists.get().unwrap()[0].images, latest);
    let incoming = app.library.playlists_incoming.as_ref().unwrap();
    assert_eq!(incoming[0].images, latest);
    app.backend.shutdown();
}

#[test]
fn confirmed_spotify_art_retires_the_override_and_accepts_later_changes() {
    for confirm_from_library in [false, true] {
        let mut app = test_app("confirmed-cover");
        let remote = |url: &str| {
            vec![crate::api::models::Image {
                url: url.into(),
                width: None,
                height: None,
            }]
        };
        let playlist = |url: &str| Playlist {
            id: "pl1".into(),
            images: remote(url),
            ..Default::default()
        };
        app.library.playlists = Loadable::Loaded(vec![playlist("old")]);
        let page = app.playlist_pages.entry("pl1".into()).or_default();
        page.playlist = Loadable::Loaded(playlist("old"));
        let generation = page.generation;
        let cover = test_cover();
        app.cover_uploads.insert("pl1".into(), 1);
        app.handle_api(ApiResponse::PlaylistCoverUploaded {
            id: "pl1".into(),
            request: 1,
            previous_urls: vec!["old".into()],
            cover: cover.clone(),
            result: Ok(()),
        });
        app.handle_api(ApiResponse::Playlist {
            id: "pl1".into(),
            generation: generation + 1,
            result: Ok(playlist("stale-generation")),
        });
        assert!(app.uploaded_covers.contains_key("pl1"));
        for url in ["old", "confirmed", "changed-elsewhere"] {
            if confirm_from_library {
                app.handle_api(ApiResponse::MyPlaylists {
                    offset: 0,
                    generation: app.library.playlists_generation,
                    result: Ok(crate::api::models::Page {
                        items: vec![playlist(url)],
                        ..Default::default()
                    }),
                });
            } else {
                app.handle_api(ApiResponse::Playlist {
                    id: "pl1".into(),
                    generation,
                    result: Ok(playlist(url)),
                });
            }
            if url == "confirmed" {
                assert_eq!(
                    app.library.playlists.get().unwrap()[0].images[0].url,
                    cover.uri
                );
                app.cover_checked("pl1", 1, remote(url), Ok(true));
            }
            let expected = if url == "old" { &cover.uri } else { url };
            if confirm_from_library {
                assert_eq!(
                    app.library.playlists.get().unwrap()[0].images[0].url,
                    expected
                );
            } else {
                assert_eq!(
                    app.playlist_pages["pl1"].playlist.get().unwrap().images[0].url,
                    expected
                );
            }
            assert_eq!(app.uploaded_covers.contains_key("pl1"), url == "old");
            if url == "confirmed" {
                assert_eq!(app.library.playlists.get().unwrap()[0].images[0].url, url);
                assert_eq!(
                    app.playlist_pages["pl1"].playlist.get().unwrap().images[0].url,
                    url
                );
            }
        }
        app.backend.shutdown();
    }
}

/// Demo mode is offline, but it reads cover art and its colours like
/// the real app: the page header and the player bar take their tint.
#[test]
fn an_offline_app_keeps_the_colours_read_from_cover_art() {
    let mut app = test_app("offline-accent");
    app.offline = true;
    // The colour arrives as the backend reports it; nothing is fetched.
    let url = "https://i.scdn.co/image/offline-accent";
    app.handle_backend_events(vec![Event::Accent {
        url: url.into(),
        palette: Ok(vec![[200, 40, 40], [40, 40, 200]]),
    }]);
    assert_eq!(
        app.tint_for(Some(url)),
        Some(app.palette.tint_from_art([200, 40, 40]))
    );
    assert_eq!(
        app.art_palettes.get(url).map(Vec::as_slice),
        Some(&[[200, 40, 40], [40, 40, 200]][..])
    );
}

/// A page asks for its cover's colour on every frame. A cover that has
/// none is read once, not again on each of those frames.
#[test]
fn a_cover_without_a_colour_is_read_once() {
    let mut app = test_app("accent-once");
    let url = "http://127.0.0.1:9/grey";
    assert_eq!(app.tint_for(Some(url)), None);
    assert!(app.accent_pending.contains(url), "the first frame asks");
    app.handle_backend_events(vec![Event::Accent {
        url: url.into(),
        palette: Ok(Vec::new()),
    }]);
    assert_eq!(app.tint_for(Some(url)), None);
    assert!(!app.accent_pending.contains(url), "later frames do not");
}

/// On a metered connection the media controls go without the large
/// cover rather than download one for every song.
#[cfg(not(target_os = "linux"))]
#[test]
fn a_metered_connection_downloads_no_cover_for_the_controls() {
    let mut app = headless_app();
    let ctx = egui::Context::default();
    let url = "https://i.scdn.co/image/metered";
    change_power(&app, |conditions| conditions.metered = true);
    assert_eq!(app.media_art_file(&ctx, url), None);
    assert!(
        app.backend.art().prefetch(&ctx, url),
        "nothing should have asked for it before"
    );
}

/// Emptying the artwork cache has to let the cover come back. The files
/// are gone, so what the loader remembers of them goes too: an entry
/// left behind answers the next request with a file that is no longer
/// there, and the playing song stays coverless until the track changes.
#[test]
fn clearing_the_artwork_cache_lets_the_cover_come_back() {
    // #given artwork that has already been asked for
    let mut app = headless_app();
    let ctx = egui::Context::default();
    app.attach(&ctx);
    let url = "https://i.scdn.co/image/abc";
    assert!(app.backend.art().prefetch(&ctx, url), "the first request");

    // #when the artwork cache is emptied
    app.actions.push(Action::ClearArtCache);
    app.apply_actions(&ctx);

    // #then the next request downloads it again
    assert!(
        app.backend.art().prefetch(&ctx, url),
        "the loader still remembers artwork that has been deleted"
    );
}
