//! Sample data for screenshots and headless rendering tests.
//!
//! Nothing here talks to Spotify: the backend is switched offline, the
//! session is marked connected, and every page is filled with plausible
//! content. Cover art comes from a public placeholder service so the artwork
//! pipeline (download, disk cache, accent colour) is exercised too.

use std::time::Instant;

use jiff::{SignedDuration, Timestamp};

use crate::api::models::{
    Album, Artist, ArtistRef, Context, Copyright, Device, Episode, Followers, Image, Owner,
    Page as ApiPage, PlayHistory, PlayableItem, PlaybackState, Playlist, PlaylistItem, Queue,
    ResumePoint, SavedAlbum, SavedEpisode, SavedShow, SavedTrack, SearchResults, Show, Track,
    TrackCount, User,
};
use crate::app::{App, RemoteSnapshot};
use crate::backend::AuthStatus;
use crate::model::*;

fn image(seed: u32) -> Vec<Image> {
    vec![
        Image {
            url: format!("https://picsum.photos/seed/spotifast{seed}/640/640"),
            width: Some(640),
            height: Some(640),
        },
        Image {
            url: format!("https://picsum.photos/seed/spotifast{seed}/300/300"),
            width: Some(300),
            height: Some(300),
        },
        Image {
            url: format!("https://picsum.photos/seed/spotifast{seed}/64/64"),
            width: Some(64),
            height: Some(64),
        },
    ]
}

const ARTISTS: &[&str] = &[
    "Bonobo",
    "Khruangbin",
    "Nils Frahm",
    "Little Simz",
    "Floating Points",
    "Jon Hopkins",
    "Sault",
    "Four Tet",
];

const ALBUMS: &[(&str, usize, &str)] = &[
    ("Fragments", 0, "2022"),
    ("Mordechai", 1, "2020"),
    ("All Melody", 2, "2018"),
    ("Sometimes I Might Be Introvert", 3, "2021"),
    ("Promises", 4, "2021"),
    ("Immunity", 5, "2013"),
    ("Untitled (Black Is)", 6, "2020"),
    ("There Is Love in You", 7, "2010"),
];

const TRACKS: &[&str] = &[
    "Rosewood",
    "Otomo",
    "Shadows",
    "Tides",
    "Elysian",
    "Closer",
    "Counterpart",
    "Sapien",
    "From You",
    "Day by Day",
    "Age of Phase",
    "Polyghost",
    "Time Moves Slow",
    "August 10",
    "So Rare",
    "Fugue",
    "Encores",
    "Sunlight",
    "My Friend the Forest",
    "Kaleidoscope",
];

/// Invented Hebrew and Arabic titles for `--demo-show rtl`: whole lines,
/// lines mixed with English, numbers, brackets, and punctuation.
#[cfg(feature = "demo")]
const RTL_TRACKS: &[(&str, &str, &str)] = &[
    ("שיר ישן (גרסה חיה)", "להקת הים", "גלים, 2024"),
    ("Song 12 שיר ישן, part 3", "Kasia & נועה", "Sessions: חלק ב"),
    ("غيوم في السماء (Live) 2024", "فرقة الغيوم", "السماء"),
    ("ليل طويل، الجزء الأول", "نور", "رحلة 7"),
    ("Tel Aviv Nights: לילות, חלק 2", "Sam & דנה", "Nights"),
    ("مدينة [Remix]", "فرقة الغيوم", "Remixes: مدينة"),
];

fn demo_added_at(index: usize, now: Timestamp) -> String {
    let age = match index {
        0 => SignedDuration::from_secs(30),
        1 => SignedDuration::from_mins(5),
        2 => SignedDuration::from_hours(3),
        3 => SignedDuration::from_hours(2 * 24),
        4 => SignedDuration::from_hours(2 * 7 * 24),
        _ => SignedDuration::from_hours((35 + index as i64) * 24),
    };
    (now - age).to_string()
}

const PLAYLISTS: &[&str] = &[
    "Discover Weekly",
    "Late night focus",
    "Sunday morning",
    "Running 2026",
    "Release Radar",
    "Berlin nights",
    "Dinner party",
    "Deep work",
    "Road trip",
    "Kitchen jams",
];

const TOP_MIXES: &[(&str, &str)] = &[
    ("Downtempo Mix", "Bonobo, Khruangbin and Floating Points"),
    ("Nils Frahm Mix", "Nils Frahm, Jon Hopkins and Four Tet"),
    ("Electronic Mix", "Four Tet, Floating Points and Bonobo"),
    ("Chill Mix", "Khruangbin, Sault and Nils Frahm"),
    ("Hip Hop Mix", "Little Simz, Sault and Khruangbin"),
    ("2010s Mix", "Jon Hopkins, Bonobo and Four Tet"),
];

fn artist_ref(index: usize) -> ArtistRef {
    ArtistRef {
        id: Some(format!("art{index}")),
        name: ARTISTS[index % ARTISTS.len()].to_string(),
        uri: Some(format!("spotify:artist:art{index}")),
    }
}

fn artist(index: usize) -> Artist {
    Artist {
        id: format!("art{index}"),
        name: ARTISTS[index % ARTISTS.len()].to_string(),
        uri: format!("spotify:artist:art{index}"),
        images: image(100 + index as u32),
        genres: vec!["electronic".into(), "downtempo".into(), "ambient".into()],
        followers: Some(Followers {
            total: 1_284_930 + index as u64 * 10_431,
        }),
        popularity: Some(70),
        ..Artist::default()
    }
}

fn album(index: usize) -> Album {
    let (name, artist_index, year) = ALBUMS[index % ALBUMS.len()];
    Album {
        id: format!("alb{index}"),
        name: name.to_string(),
        uri: format!("spotify:album:alb{index}"),
        album_type: Some(if index % 4 == 3 {
            "single".into()
        } else {
            "album".into()
        }),
        total_tracks: Some(12),
        images: image(200 + index as u32),
        artists: vec![artist_ref(artist_index)],
        release_date: Some(match index {
            1 => year.to_string(), // known only to the year
            _ => format!("{year}-03-1{}", index % 9),
        }),
        label: Some("Ninja Tune".into()),
        copyrights: vec![Copyright {
            text: format!("{year} Ninja Tune"),
            kind: "C".into(),
        }],
        ..Album::default()
    }
}

fn track(index: usize) -> Track {
    let album_index = index % ALBUMS.len();
    let mut album = album(album_index);
    album.tracks = None;
    Track {
        id: Some(format!("trk{index}")),
        name: TRACKS[index % TRACKS.len()].to_string(),
        uri: format!("spotify:track:trk{index}"),
        duration_ms: 180_000 + (index as u32 * 37_000) % 240_000,
        explicit: index % 7 == 3,
        artists: vec![artist_ref(album_index)],
        album: Some(album),
        track_number: Some((index % 12) as u32 + 1),
        disc_number: Some(1),
        popularity: Some(60 + (index % 40) as u8),
        ..Track::default()
    }
}

fn playlist(index: usize) -> Playlist {
    let name = PLAYLISTS[index % PLAYLISTS.len()];
    let spotify_owned = matches!(name, "Discover Weekly" | "Release Radar");
    Playlist {
        id: format!("pl{index}"),
        name: name.to_string(),
        uri: format!("spotify:playlist:pl{index}"),
        description: Some(if spotify_owned {
            "Your weekly mixtape of fresh music. Enjoy new music and deep cuts picked for you. Updates every Monday.".into()
        } else {
            String::new()
        }),
        images: image(300 + index as u32),
        owner: Owner {
            id: Some(if spotify_owned {
                "spotify".into()
            } else {
                "demo".into()
            }),
            display_name: Some(if spotify_owned {
                "Spotify".into()
            } else {
                "Carmine".into()
            }),
            uri: None,
        },
        public: Some(index.is_multiple_of(2)),
        collaborative: false,
        snapshot_id: Some("snap".into()),
        tracks: Some(TrackCount {
            total: 30 + index as u32 * 7,
        }),
        followers: Some(Followers {
            total: if spotify_owned {
                1_845_680
            } else {
                12_345 + index as u64
            },
        }),
        ..Playlist::default()
    }
}

fn top_mix(index: usize) -> Playlist {
    let (name, artists) = TOP_MIXES[index % TOP_MIXES.len()];
    Playlist {
        id: format!("mix{index}"),
        name: name.to_string(),
        uri: format!("spotify:playlist:mix{index}"),
        description: Some(artists.to_string()),
        images: image(600 + index as u32),
        owner: Owner {
            id: Some("spotify".into()),
            display_name: Some("Spotify".into()),
            uri: None,
        },
        tracks: Some(TrackCount { total: 50 }),
        ..Playlist::default()
    }
}

fn episode(index: usize, show_index: usize) -> Episode {
    Episode {
        id: format!("ep{show_index}_{index}"),
        name: format!("Episode {}: {}", 120 - index, TRACKS[(index * 3) % TRACKS.len()]),
        uri: format!("spotify:episode:ep{show_index}_{index}"),
        duration_ms: 2_400_000 + (index as u32 * 311_000) % 2_000_000,
        description: "A conversation about how software gets made, why some tools feel fast, and what we can learn from the people who build them. Recorded live.".into(),
        images: image(400 + index as u32),
        release_date: Some(format!("2026-0{}-{:02}", 1 + index % 8, 1 + index % 27)),
        resume_point: Some(ResumePoint {
            fully_played: index.is_multiple_of(5),
            resume_position_ms: if index % 3 == 1 { 600_000 } else { 0 },
        }),
        show: Some(show(show_index)),
        ..Episode::default()
    }
}

fn show(index: usize) -> Show {
    Show {
        id: format!("sh{index}"),
        name: ["Rework", "Song Exploder", "The Rest Is History", "Darknet Diaries"][index % 4].into(),
        uri: format!("spotify:show:sh{index}"),
        publisher: ["37signals", "Hrishikesh Hirway", "Goalhanger", "Jack Rhysider"][index % 4].into(),
        description: "A podcast about a better way to work and run your business. Hosted by the founders of 37signals.".into(),
        images: image(500 + index as u32),
        total_episodes: Some(84),
        ..Show::default()
    }
}

fn page<T>(items: Vec<T>) -> ApiPage<T> {
    let total = items.len() as u32;
    ApiPage {
        items,
        total,
        limit: total,
        offset: 0,
        next: None,
    }
}

#[cfg(feature = "demo")]
const DEMO_LOCAL_FOUND: &str = "spotify:local:Demo+Artist:Home+Recordings:Kitchen+Demo:184";
#[cfg(feature = "demo")]
const DEMO_LOCAL_MISSING: &str = "spotify:local:Demo+Artist:Home+Recordings:Lost+Take:203";

/// Makes the third and fifth rows of `playlist:pl1` local files.
#[cfg(feature = "demo")]
fn demo_local_rows(app: &mut App) {
    let Some(page) = app.playlist_pages.get_mut("pl1") else {
        return;
    };
    for (row, uri, title, ms) in [
        (2, DEMO_LOCAL_FOUND, "Kitchen Demo", 184_000),
        (4, DEMO_LOCAL_MISSING, "Lost Take", 203_000),
    ] {
        if let Some(item) = page.items.items.get_mut(row) {
            item.is_local = true;
            item.item = Some(PlayableItem::Track(Track {
                uri: uri.into(),
                name: title.into(),
                is_local: true,
                duration_ms: ms,
                artists: vec![crate::api::models::ArtistRef {
                    name: "Demo Artist".into(),
                    ..Default::default()
                }],
                album: Some(crate::api::models::Album {
                    name: "Home Recordings".into(),
                    ..Default::default()
                }),
                ..Default::default()
            }));
        }
    }
    page.items.revision = page.items.revision.wrapping_add(1);
}

/// Populates the offline app with cards for screenshots and UI tests.
pub fn populate(app: &mut App) {
    app.soloist_onboarding = crate::settings::SoloistOnboarding::Complete;
    app.backend.set_offline(true);
    app.offline = true;
    // A demo never reads the real login registration; it shows it off.
    app.autostart = Some(fastframe_autostart::State::Off);
    app.auth = AuthStatus::Connected {
        username: "demo".into(),
    };
    app.local_device_id = Some("local-demo".into());
    app.local_ready = true;
    app.local_playback = crate::backend::LocalPlayback::Ready {
        device_id: "local-demo".into(),
    };
    app.user = Some(User {
        id: "demo".into(),
        display_name: Some("Carmine".into()),
        images: image(1),
        product: Some("premium".into()),
        country: Some("DE".into()),
        uri: Some("spotify:user:demo".into()),
    });

    app.backend
        .downloads()
        .preset("demo", crate::downloads::index::Library::default());

    let playlists: Vec<Playlist> = (0..PLAYLISTS.len()).map(playlist).collect();
    for playlist in &playlists {
        app.saved.insert(playlist.uri.clone(), true);
    }
    app.library.playlists = Loadable::Loaded(playlists.clone());

    let tracks: Vec<Track> = (0..40).map(track).collect();
    for (index, track) in tracks.iter().enumerate() {
        app.saved.insert(track.uri.clone(), index % 3 == 0);
    }

    // Playlist page.
    let mut playlist_page = PlaylistPage {
        playlist: Loadable::Loaded(playlists[1].clone()),
        ..PlaylistPage::default()
    };
    let demo_now = Timestamp::now();
    playlist_page.items.absorb(
        0,
        page(
            tracks
                .iter()
                .enumerate()
                .map(|(index, track)| PlaylistItem {
                    // The first rows deliberately cover each relative-date
                    // unit; the rest remain absolute dates.
                    added_at: Some(demo_added_at(index, demo_now)),
                    is_local: false,
                    // Use multiple contributors so Added By and the byline render.
                    added_by: Some(crate::api::models::UserRef {
                        id: Some(if index % 3 == 1 { "kasia" } else { "sam" }.into()),
                    }),
                    item: Some(PlayableItem::Track(track.clone())),
                    track: None,
                })
                .collect(),
        ),
    );
    playlist_page.contributors.insert("kasia".into());
    playlist_page.contributors.insert("sam".into());
    app.playlist_pages.insert("pl1".into(), playlist_page);
    app.user_names.insert("kasia".into(), Some("Kasia".into()));
    app.user_names.insert("sam".into(), Some("Sam".into()));
    // The playlist owner's picture, as the profile view would answer.
    app.user_images.insert(
        "demo".into(),
        Some(image(1).first().map(|image| image.url.clone()).unwrap()),
    );
    let mut discover_page = PlaylistPage {
        playlist: Loadable::Loaded(playlists[0].clone()),
        ..PlaylistPage::default()
    };
    discover_page.items.absorb(
        0,
        page(
            tracks
                .iter()
                .rev()
                .take(30)
                .map(|track| PlaylistItem {
                    added_at: Some("2026-08-24T05:00:00Z".into()),
                    is_local: false,
                    added_by: None,
                    item: Some(PlayableItem::Track(track.clone())),
                    track: None,
                })
                .collect(),
        ),
    );
    app.playlist_pages.insert("pl0".into(), discover_page);
    // Two songs hidden in Discover Weekly, greyed out and skipped.
    app.hidden_songs.insert(
        playlists[0].uri.clone(),
        tracks
            .iter()
            .rev()
            .skip(2)
            .step_by(5)
            .take(2)
            .map(|track| track.uri.clone())
            .collect(),
    );
    app.hidden_songs_revision += 1;

    // Album page.
    let mut album_page = AlbumPage {
        album: Loadable::Loaded(album(0)),
        ..AlbumPage::default()
    };
    album_page
        .tracks
        .absorb(0, page(tracks.iter().take(12).cloned().collect()));
    app.album_pages.insert("alb0".into(), album_page);
    app.saved.insert("spotify:album:alb0".into(), true);

    // Artist page.
    let mut artist_page = ArtistPage {
        artist: Loadable::Loaded(artist(0)),
        top_tracks: Loadable::Loaded(tracks.iter().take(10).cloned().collect()),
        related: Loadable::Loaded((1..8).map(artist).collect()),
        playlists: Loadable::Loaded(
            (0..6)
                .map(|index| {
                    let mut list = playlist(index);
                    list.id = format!("artpl{index}");
                    list.uri = format!("spotify:playlist:artpl{index}");
                    list.name = match index {
                        0 => format!("This Is {}", artist(0).name),
                        1 => format!("{} Radio", artist(0).name),
                        _ => list.name,
                    };
                    list
                })
                .collect(),
        ),
        ..ArtistPage::default()
    };
    let mut albums = PagedList::default();
    albums.absorb(0, page((0..8).map(album).collect()));
    artist_page
        .albums
        .insert(DiscographyFilter::All.groups().to_string(), albums);
    app.artist_pages.insert("art0".into(), artist_page);
    app.saved.insert("spotify:artist:art0".into(), true);

    // Play counts for the album's songs and the artist's popular ones.
    for (index, track) in tracks.iter().take(12).enumerate() {
        let plays = 1_348_772_019 / (index as u64 * 3 + 1) + index as u64 * 7_919;
        app.play_counts.insert(track.uri.clone(), plays);
    }
    for uri in [album(0).uri, artist(0).uri] {
        app.play_count_reads
            .insert(uri, crate::app::PlayCountRead::Answered);
    }

    // Show page.
    let mut show_page = ShowPage {
        show: Loadable::Loaded(show(0)),
        ..ShowPage::default()
    };
    show_page
        .episodes
        .absorb(0, page((0..15).map(|index| episode(index, 0)).collect()));
    app.show_pages.insert("sh0".into(), show_page);

    // Radio pages, for a song and for a playlist. A song radio starts with
    // the song it is based on; a playlist radio has no song seed.
    for (seed, songs) in [
        ("spotify:track:trk0", tracks[..30].to_vec()),
        ("spotify:playlist:pl1", tracks[8..38].to_vec()),
    ] {
        app.radio_pages.insert(
            seed.into(),
            RadioPage {
                songs: Loadable::Loaded(songs),
                ..RadioPage::default()
            },
        );
    }

    // Library.
    app.library.liked.absorb(
        0,
        page(
            tracks
                .iter()
                .filter(|track| app.saved.get(&track.uri) == Some(&true))
                .map(|track| SavedTrack {
                    added_at: Some("2026-06-12T08:30:00Z".into()),
                    track: track.clone(),
                })
                .collect(),
        ),
    );
    app.library.albums.absorb(
        0,
        page(
            (0..8)
                .map(|index| SavedAlbum {
                    added_at: None,
                    album: album(index),
                })
                .collect(),
        ),
    );
    app.library.artists.items = (0..8).map(artist).collect();
    app.library.artists.loaded_once = true;
    app.library.artists.complete = true;
    app.library.shows.absorb(
        0,
        page(
            (0..4)
                .map(|index| SavedShow {
                    added_at: None,
                    show: show(index),
                })
                .collect(),
        ),
    );
    app.library.episodes.absorb(
        0,
        page(
            (0..6)
                .map(|index| SavedEpisode {
                    added_at: None,
                    episode: episode(index, index % 4),
                })
                .collect(),
        ),
    );

    // Home.
    app.home.requested = true;
    app.home.loaded_at = Some(Instant::now());
    // Played from playlists, an album, Liked Songs, and on their own, as
    // Spotify's history reports them, for Home's quick-access tiles.
    let contexts = [
        Some("spotify:playlist:pl1".to_string()),
        Some("spotify:playlist:pl1".to_string()),
        None,
        Some("spotify:album:alb2".to_string()),
        Some("spotify:user:demo:collection".to_string()),
        Some("spotify:playlist:pl4".to_string()),
        None,
        Some("spotify:album:alb0".to_string()),
        Some("spotify:playlist:pl6".to_string()),
    ];
    app.home.recently_played = Loadable::Loaded(
        tracks
            .iter()
            .skip(5)
            .take(12)
            .enumerate()
            .map(|(index, track)| PlayHistory {
                track: track.clone(),
                played_at: Some("2026-08-26T21:12:00Z".into()),
                context: contexts.get(index).cloned().flatten().map(|uri| {
                    crate::api::models::Context {
                        kind: uri.split(':').nth(1).unwrap_or_default().to_string(),
                        uri,
                    }
                }),
            })
            .collect(),
    );
    // Listening statistics: some songs far more than others, over a year.
    app.stats = Default::default();
    let now = Timestamp::now().as_second();
    for (index, track) in tracks.iter().take(24).enumerate() {
        for play in 0..(24 - index) {
            let ago = (play * (index % 5 + 1) * 9) as i64 * 24 * 60 * 60 / 4;
            app.stats
                .record(track, now - ago - index as i64 * 600, track.duration_ms);
        }
    }
    // Recents tab (queue sidebar) – deduped, timestamped, paginated.
    let recents_now = Timestamp::now();
    app.recents.items = tracks
        .iter()
        .skip(2)
        .take(24)
        .enumerate()
        .map(|(index, track)| PlayHistory {
            track: track.clone(),
            played_at: Some(demo_added_at(index, recents_now)),
            context: None,
        })
        .collect();
    app.recents.loaded_once = true;
    app.recents.loading = false;
    app.recents.error = None;
    // Has more to load (before cursor of oldest item).
    let oldest = recents_now - SignedDuration::from_hours(48);
    // Cursor is unix millis; jiff Timestamp exposes seconds + nanos.
    let millis = oldest.as_second() * 1000 + i64::from(oldest.subsec_nanosecond() / 1_000_000);
    app.recents.after = Some(millis.to_string());
    app.recents.complete = false;
    // Podcast shelf: episodes to continue and new ones, dated from today so
    // the new ones stay new.
    let today = jiff::ZonedDateTime::now().date();
    app.home.podcasts = (0..4)
        .map(|show_index| {
            let episodes = (0..3)
                .map(|position| {
                    let mut episode = episode(show_index * 3 + position, show_index);
                    let age = (show_index * 4 + position * 7) as i64;
                    episode.release_date = today
                        .checked_sub(jiff::Span::new().days(age))
                        .ok()
                        .map(|date| date.to_string());
                    let started = match (show_index, position) {
                        (0, 0) => Some(1_200_000),
                        (1, 1) | (3, 1) => Some(900_000),
                        (1, 0) | (2, 0) => Some(0),
                        _ => None,
                    };
                    episode.resume_point = Some(ResumePoint {
                        fully_played: started.is_none(),
                        resume_position_ms: started.unwrap_or(0),
                    });
                    episode.show = None;
                    episode
                })
                .collect();
            (show(show_index), episodes)
        })
        .collect();
    app.home.podcasts_generation = app.home.generation;
    app.home.top_artists = Loadable::Loaded((0..8).map(artist).collect());
    let top_preview: Vec<_> = tracks.iter().skip(10).take(10).cloned().collect();
    let top_all: Vec<_> = tracks.iter().skip(10).cloned().collect();
    app.home.top_tracks = Loadable::Loaded(top_preview.clone());
    app.home.top_tracks_by_period = [
        Loadable::Loaded(top_preview.clone()),
        Loadable::Loaded(top_preview.clone()),
        Loadable::Loaded(top_preview),
    ];
    app.home.top_songs = Loadable::Loaded(top_all.clone());
    app.home.top_songs_by_period = [
        Loadable::Loaded(top_all.clone()),
        Loadable::Loaded(top_all.clone()),
        Loadable::Loaded(top_all),
    ];
    app.home.top_songs_complete = true;
    app.home.top_songs_by_period_complete = [true, true, true];
    app.home.recommendations = Loadable::Loaded(tracks.iter().skip(20).take(10).cloned().collect());
    app.home.made_for_you = Loadable::Loaded(playlists.iter().take(10).cloned().collect());
    app.home.top_mixes = Loadable::Loaded((0..TOP_MIXES.len()).map(top_mix).collect());
    // New releases: this autumn's records, newest first, and their songs.
    let releases: Vec<Album> = (0..8)
        .map(|index| {
            let mut release = album(index);
            release.release_date = Some(format!("2026-10-{:02}", 16 - index * 2));
            release
        })
        .collect();
    app.home.new_release_tracks = Loadable::Loaded(
        releases
            .iter()
            .enumerate()
            .flat_map(|(index, release)| {
                let songs = if release.is_single_release() { 1 } else { 3 };
                (0..songs).map(move |song| {
                    let mut track = track(index + song * ALBUMS.len());
                    track.album = Some(release.clone());
                    track.artists.clone_from(&release.artists);
                    track
                })
            })
            .collect(),
    );
    app.home.new_release_tracks_for = releases.iter().map(|release| release.uri.clone()).collect();
    app.home.new_releases = Loadable::Loaded(releases);

    // Search.
    app.search.query = "Bonobo".into();
    app.search.committed = "Bonobo".into();
    app.search.results = Loadable::Loaded(SearchResults {
        tracks: Some(page(tracks.iter().take(10).cloned().collect())),
        artists: Some(page((0..6).map(artist).collect())),
        albums: Some(page((0..6).map(album).collect())),
        playlists: Some(page(playlists.iter().take(6).cloned().collect())),
        shows: Some(page((0..4).map(show).collect())),
        episodes: Some(page((0..4).map(|index| episode(index, 1)).collect())),
    });
    app.settings.search_history = vec!["Khruangbin".into(), "ambient".into(), "Rework".into()];

    // Playback: a remote speaker is playing the second playlist.
    app.queue = Loadable::Loaded(Queue {
        currently_playing: Some(PlayableItem::Track(tracks[0].clone())),
        queue: tracks
            .iter()
            .skip(1)
            .take(12)
            .cloned()
            .map(PlayableItem::Track)
            .collect(),
    });
    app.devices = vec![
        Device {
            id: Some("local-demo".into()),
            name: "Spotifast".into(),
            is_active: false,
            is_restricted: false,
            volume_percent: Some(70),
            supports_volume: Some(true),
            kind: "computer".into(),
        },
        Device {
            id: Some("remote1".into()),
            name: "Kitchen speaker".into(),
            is_active: true,
            is_restricted: false,
            volume_percent: Some(62),
            supports_volume: Some(true),
            kind: "speaker".into(),
        },
        Device {
            id: Some("remote2".into()),
            name: "Pixel 9".into(),
            is_active: false,
            is_restricted: false,
            volume_percent: Some(40),
            supports_volume: Some(true),
            kind: "smartphone".into(),
        },
    ];
    // Include an unsigned ZeroConf receiver in the device picker.
    app.receivers = vec![crate::zeroconf::Receiver {
        name: "House Spotify".into(),
        device_id: Some("house-speaker".into()),
        address: std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 42)),
        port: 5555,
        path: "/zc".into(),
        cast: false,
    }];
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            device: Some(app.devices[1].clone()),
            repeat_state: "off".into(),
            shuffle_state: true,
            context: Some(Context {
                uri: playlists[1].uri.clone(),
                kind: "playlist".into(),
            }),
            timestamp: 0,
            progress_ms: Some(83_000),
            is_playing: true,
            item: Some(PlayableItem::Track(tracks[0].clone())),
            currently_playing_type: Some("track".into()),
        },
        received_at: Instant::now(),
    });
    for track in &tracks {
        if let Some(id) = &track.id {
            app.track_cache.insert(id.clone(), track.clone());
        }
    }
}

#[cfg(feature = "demo")]
fn cast_devices(app: &mut App, connecting: bool) {
    app.show_devices = true;
    app.receivers.push(crate::zeroconf::Receiver {
        name: "Living room".into(),
        device_id: Some(crate::cast::device_id("Living room")),
        address: "192.168.1.43".parse().unwrap(),
        port: 8009,
        path: "/".into(),
        cast: true,
    });
    if connecting {
        app.activating_receiver = Some("Living room".into());
    }
}

#[cfg(any(test, feature = "demo"))]
/// Audio outputs as fastframe-audio lists them on Windows: WASAPI endpoint
/// ids, shown by name.
fn demo_outputs() -> Vec<fastframe_audio::DeviceInfo> {
    [
        ("Speakers (Realtek High Definition Audio)", "4d1c"),
        ("VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)", "8a07"),
        (
            "VoiceMeeter Aux Input (VB-Audio VoiceMeeter AUX VAIO)",
            "8a08",
        ),
        ("LG TV (NVIDIA High Definition Audio)", "c3e2"),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (name, guid))| fastframe_audio::DeviceInfo {
        id: fastframe_audio::DeviceId::new(format!(
            "{{0.0.0.00000000}}.{{{guid}5f3e-9b1a-4c2d-8e7f-00000000000{index}}}"
        )),
        name: name.into(),
        is_default: index == 0,
    })
    .collect()
}

fn sonos_devices(app: &mut App, active: bool) {
    app.show_devices = true;
    app.receivers = vec![crate::zeroconf::Receiver {
        name: "Office".into(),
        device_id: Some("office".into()),
        address: "192.168.1.10".parse().unwrap(),
        port: 1400,
        path: "/spotifyzc".into(),
        cast: false,
    }];
    app.devices
        .retain(|device| device.id.as_deref() != Some("office"));
    if active {
        for device in &mut app.devices {
            device.is_active = false;
        }
        let device = Device {
            id: Some("office".into()),
            name: "Office".into(),
            is_active: true,
            is_restricted: true,
            volume_percent: Some(8),
            supports_volume: Some(true),
            kind: "speaker".into(),
        };
        if let Some(remote) = &mut app.remote {
            remote.state.device = Some(device.clone());
        }
        app.devices.push(device);
    }
}

/// Words to go with the sample track, timed so that the one being sung
/// sits mid-panel at the demo's playback position.
#[cfg(any(test, feature = "demo"))]
fn sample_lyrics() -> crate::lyrics::Lyrics {
    let lines = [
        (40_000, "Streetlights blinking down the river road"),
        (46_500, "Every window holding someone's evening"),
        (53_000, "I keep the radio low so you can sleep"),
        (59_500, "Counting mile markers like a rosary"),
        (66_000, "We left the city with the tank half full"),
        (72_500, "And a map that only shows the way back"),
        (79_000, "But the night is wide and the road is long"),
        (85_500, "And there's nowhere I would rather be"),
        (92_000, "Coffee going cold in the cup holder"),
        (98_500, "Your hand asleep on the gear stick"),
        (105_000, "Somewhere past the county line"),
        (111_500, "The stars come out to see us through"),
        (118_000, "Still the night is wide and the road is long"),
        (124_500, "And there's nowhere I would rather be"),
    ];
    crate::lyrics::Lyrics {
        lines: lines
            .iter()
            .map(|(at_ms, text)| crate::lyrics::Line {
                at_ms: Some(*at_ms),
                text: (*text).to_string(),
                words: Vec::new(),
            })
            .collect(),
        synced: true,
        instrumental: false,
        translation: None,
    }
}

/// Invented friends for `--demo-show friends`: one listening now, long
/// titles in two scripts, and each kind of place a song plays from.
#[cfg(feature = "demo")]
fn demo_friends() -> Vec<crate::session_reads::FriendActivity> {
    let now = jiff::Timestamp::now().as_millisecond();
    let friend = |name: &str,
                  minutes: i64,
                  playing: bool,
                  track: &str,
                  artist: &str,
                  context: Option<(&str, &str)>| {
        crate::session_reads::FriendActivity {
            user_uri: format!("spotify:user:{}", name.to_lowercase()),
            user_name: name.into(),
            image_url: None,
            timestamp_ms: now - minutes * 60_000,
            playing,
            track_uri: "spotify:track:4uLU6hMCjMI75M1A2tKUQC".into(),
            track_name: track.into(),
            artist_uri: Some("spotify:artist:0OdUWJ0sBjDrqHygGUXeCF".into()),
            artist_name: artist.into(),
            album_uri: Some("spotify:album:6akEvsycLGftJxYudPjmqK".into()),
            cover_url: None,
            context_uri: context.map(|(uri, _)| uri.to_string()),
            context_name: context.map(|(_, name)| name.to_string()),
        }
    };
    vec![
        friend(
            "Ana",
            0,
            true,
            "Northern Lights",
            "The Glass Harbour",
            Some((
                "spotify:album:6akEvsycLGftJxYudPjmqK",
                "A Thousand Things I Could Tell You",
            )),
        ),
        friend(
            "Marek",
            58,
            false,
            "Legendary Duo",
            "Aleshen",
            Some((
                "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
                "Late night drive",
            )),
        ),
        friend(
            "Yuki",
            75,
            false,
            "熱異常 (feat. 宵崎奏&朝比奈まふゆ&東雲絵名&暁山瑞希&KAITO)",
            "25時、ナイトコードで。",
            Some(("spotify:user:yuki:collection", "")),
        ),
        friend(
            "Sam Whitfield-Montgomery",
            1300,
            false,
            "Maneater",
            "Nelly Furtado",
            Some(("spotify:artist:0OdUWJ0sBjDrqHygGUXeCF", "Nelly Furtado")),
        ),
        friend(
            "Lee",
            7200,
            false,
            "Paper Moon Static",
            "Velvetroot Drift",
            Some(("spotify:track:4uLU6hMCjMI75M1A2tKUQC", "Paper Moon Static")),
        ),
    ]
}

#[cfg(feature = "demo")]
fn downloads() -> crate::downloads::index::Library {
    use crate::downloads::index::{Library, Problem, State};
    let mut library = Library::default();
    let songs = |range: std::ops::Range<usize>| -> Vec<String> {
        range.map(|index| track(index).uri).collect()
    };
    for (uri, name, members) in [
        ("spotify:playlist:pl1", PLAYLISTS[1], songs(0..24)),
        ("spotify:album:alb2", ALBUMS[2].0, songs(24..32)),
    ] {
        library.add(uri, name, None);
        library.set_members(uri, members);
    }
    for index in [33, 34, 35] {
        let song = track(index);
        library.add(&song.uri, &song.name, None);
    }
    for (index, song) in (0..40).map(track).enumerate() {
        let Some(item) = library.items.get_mut(&song.uri) else {
            continue;
        };
        item.title = song.name.clone();
        item.subtitle = song.artists[0].name.clone();
        item.image = song
            .album
            .and_then(|album| album.images.first().map(|i| i.url.clone()));
        item.file = Some(format!("{index:040x}"));
        item.size = 4_000_000 + 370_000 * index as u64;
        // The album was downloaded before the quality changed.
        item.quality = if (24..=31).contains(&index) { 160 } else { 320 };
        item.state = match index {
            0..=8 | 24..=31 | 33 => State::Done,
            35 => State::Problem(Problem::NoSpace),
            _ => State::Waiting,
        };
        if index == 9 {
            item.received = item.size * 2 / 3;
        }
    }
    library.pause(&track(34).uri);
    library
}

/// Applies `--demo-page` and `--demo-show`.
/// Makes the displayed song this computer's playback, with that song's own
/// metadata, so the player bar draws the same as without it.
#[cfg(feature = "demo")]
fn play_here(app: &mut App) {
    app.local_ready = true;
    let now = app.now_playing();
    app.local.track = Some(crate::player::LocalTrack {
        uri: now.as_ref().map(|now| now.uri.clone()).unwrap_or_default(),
        title: now
            .as_ref()
            .map(|now| now.title.clone())
            .unwrap_or_default(),
        artists: now
            .as_ref()
            .map(|now| now.artists.clone())
            .unwrap_or_default(),
        album: now
            .as_ref()
            .map(|now| now.album_name.clone())
            .unwrap_or_default(),
        art_url: now.as_ref().and_then(|now| now.art_url.clone()),
        art_small_url: now.as_ref().and_then(|now| now.art_small.clone()),
        duration_ms: now.as_ref().map(|now| now.duration_ms).unwrap_or_default(),
        is_episode: now.as_ref().is_some_and(|now| now.show_id.is_some()),
    });
    app.local.volume = app.settings.volume;
    // Where the displayed song was, so the player bar shows the same time.
    app.local.position_ms = now.as_ref().map_or(0, |now| now.position_ms);
}

/// Makes this computer play an episode, a third of the way through.
#[cfg(feature = "demo")]
fn play_episode_here(app: &mut App) {
    play_here(app);
    if let Some(track) = &mut app.local.track {
        track.uri = "spotify:episode:4rOoJ6Egrf8K2IrywzwOMk".into();
        track.title = "The sound of a city at night".into();
        track.album = "Field Notes".into();
        track.artists = vec![crate::api::models::ArtistRef {
            name: "Field Notes".into(),
            ..Default::default()
        }];
        track.duration_ms = 2_700_000;
        track.is_episode = true;
    }
    app.local.position_ms = 900_000;
    app.local.playback = crate::player::Playback::Paused;
}

/// Half a second of stereo sound shaped like a busy mix, the same every
/// time: a bass line, chords and their overtones at uneven levels up
/// through the mids and highs, a bright hi-hat hiss and pink noise
/// beneath, so a visualizer shows peaks across the whole range rather
/// than a slope from the bass.
#[cfg(feature = "demo")]
pub(crate) fn demo_sound() -> Vec<f64> {
    // Frequency and level of each partial, uneven on purpose so
    // neighbouring bands stand at different heights.
    const PARTIALS: [(f64, f64); 18] = [
        (55.0, 0.16),
        (110.0, 0.07),
        (146.8, 0.1),
        (196.0, 0.04),
        (246.9, 0.09),
        (392.0, 0.03),
        (523.3, 0.08),
        (740.0, 0.025),
        (880.0, 0.07),
        (1174.7, 0.02),
        (1568.0, 0.06),
        (2093.0, 0.018),
        (2637.0, 0.05),
        (3520.0, 0.014),
        (4698.6, 0.04),
        (6271.9, 0.012),
        (8372.0, 0.03),
        (11175.3, 0.01),
    ];
    let rate = f64::from(librespot_playback::SAMPLE_RATE);
    let mut seed = 0x2545_f491_u32;
    let mut white = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        f64::from(seed) / f64::from(u32::MAX) - 0.5
    };
    // Paul Kellet's economy filter turns white noise pink; the difference
    // of two white samples leaves only the treble, like a hi-hat.
    let (mut b0, mut b1, mut b2, mut last) = (0.0, 0.0, 0.0, 0.0);
    (0..librespot_playback::SAMPLE_RATE as usize / 2)
        .flat_map(|index| {
            let time = index as f64 / rate;
            let noise = white();
            b0 = 0.99765 * b0 + noise * 0.099_046;
            b1 = 0.963 * b1 + noise * 0.296_516_4;
            b2 = 0.57 * b2 + noise * 1.052_691_3;
            let pink = (b0 + b1 + b2 + noise * 0.1848) * 0.12;
            let hiss = (noise - last) * 0.05;
            last = noise;
            let sample = PARTIALS
                .iter()
                .map(|(hertz, level)| {
                    // Everything above the bass half again as loud, so the
                    // treble bars stand tall too.
                    let level = if *hertz > 100.0 { level * 1.5 } else { *level };
                    level * (time * hertz * std::f64::consts::TAU).sin()
                })
                .sum::<f64>()
                + pink
                + hiss;
            [sample, sample]
        })
        .collect()
}

/// A Client ID of the right shape that Spotify never issued.
#[cfg(feature = "demo")]
const DEMO_CLIENT_ID: &str = "0123456789abcdef0123456789abcdef";

/// Select sample pages and UI states for deterministic, unauthenticated demos.
/// The By You fixtures cover owned rows and an intentionally unmatched search.
#[cfg(feature = "demo")]
pub fn apply_flags(app: &mut App, page: Option<&str>, show: Option<&str>) {
    if matches!(page, Some("prerelease" | "prerelease-fog-lake")) {
        let uri = "spotify:prerelease:0kRaNkRxpO16BjxJU0IQAL";
        if let Ok(mut data) =
            crate::prerelease::Prerelease::decode(include_bytes!("testdata/prerelease.pb"), uri)
        {
            let body: serde_json::Value = if page == Some("prerelease-fog-lake") {
                let body: serde_json::Value =
                    serde_json::from_str(include_str!("testdata/fog-lake-prerelease-album.json"))
                        .unwrap();
                let card = crate::prerelease::UpcomingRelease::from_artist(
                    &serde_json::from_str(include_str!("testdata/artist-prerelease.json")).unwrap(),
                )
                .unwrap()
                .unwrap();
                data.uri = card.uri;
                data.release_unix = Some(Timestamp::now().as_second() + 14 * 86400);
                data.album.uri = body["data"]["albumUnion"]["uri"].as_str().unwrap().into();
                data.album.id = data.album.uri.rsplit(':').next().unwrap().into();
                data.album.name = card.name;
                data.album.images = card.images;
                data.album.artists = vec![crate::api::models::ArtistRef {
                    id: Some("04GCjO1r1hPelibCUq9S8H".into()),
                    name: "Fog Lake".into(),
                    uri: Some("spotify:artist:04GCjO1r1hPelibCUq9S8H".into()),
                }];
                body
            } else {
                serde_json::from_str(include_str!("testdata/prerelease-album.json")).unwrap()
            };
            let (tracks, total) = data.album_preview(&body).unwrap();
            if let Some(rows) = body
                .pointer("/data/albumUnion/tracksV2/items")
                .and_then(|rows| rows.as_array())
            {
                for row in rows {
                    if let (Some(uri), Some(count)) = (
                        row.pointer("/track/uri").and_then(|v| v.as_str()),
                        row.pointer("/track/playcount")
                            .and_then(|v| v.as_str())
                            .and_then(|v| v.parse::<u64>().ok()),
                    ) {
                        app.play_counts.insert(uri.into(), count);
                    }
                }
                app.play_count_reads
                    .insert(data.album.uri.clone(), crate::app::PlayCountRead::Answered);
            }
            data.tracks = tracks;
            data.album.total_tracks = Some(total);
            data.saved = Some(false);
            let id = data.album.id.clone();
            app.album_pages.insert(
                id.clone(),
                AlbumPage {
                    album: Loadable::Loaded(data.album.clone()),
                    prerelease: Some(data),
                    ..Default::default()
                },
            );
            app.local_ready = true;
            app.open(Page::Album(id));
        }
    }
    if let Some(page) = page.and_then(Page::decode) {
        app.open(page);
    }
    for surface in show.unwrap_or("").split(',').map(str::trim) {
        match surface {
            "stats-empty" => app.stats.clear(),
            "home-shelves" => {
                use crate::home_sections::{HomeItem, HomeShelf};
                let shelf = |name: &str, title: &str, items: Vec<HomeItem>| HomeShelf {
                    uri: format!("spotify:section:{name}"),
                    title: title.into(),
                    items,
                };
                let playlists = |range: std::ops::Range<usize>| {
                    range.map(|i| HomeItem::Playlist(playlist(i))).collect()
                };
                let albums = (0..8)
                    .filter_map(|i| track(i).album)
                    .map(HomeItem::Album)
                    .collect();
                app.home.shelves = Loadable::Loaded(vec![
                    shelf("tiles", "", playlists(0..6)),
                    shelf("mixes", "Made For Carmine", playlists(0..8)),
                    shelf("tonight", "For tonight", albums),
                    shelf("missed", "Your songs miss you", playlists(2..10)),
                ]);
                app.open(Page::Home);
            }
            "local-library" | "local-library-empty" => {
                app.settings.local_folders = vec!["/home/you/Music".into()];
                let songs = (0..30)
                    .map(|i| {
                        let track = track(i);
                        let artist = track.artists.first().map(|a| a.name.clone());
                        let album = track.album.map(|a| a.name);
                        let artist = artist.unwrap_or_default();
                        crate::local_library::Song {
                            uri: format!("spotify:local:{i}:::{i}"),
                            title: track.name,
                            album: album.unwrap_or_default(),
                            album_artist: artist.clone(),
                            artist,
                            number: i as u32 + 1,
                            disc: 1,
                            year: Some(2000 + i as u32 % 20),
                            duration_ms: track.duration_ms,
                            ..Default::default()
                        }
                    })
                    .filter(|_| surface == "local-library")
                    .collect();
                app.local_index =
                    Loadable::Loaded(std::sync::Arc::new(crate::local_library::index(songs)));
                app.open(Page::LocalFiles);
            }
            "smart-shuffle" => {
                let entries = (0..24)
                    .map(|index| crate::smart_shuffle::Entry {
                        track: track(index),
                        added: index % 5 == 3,
                    })
                    .collect();
                app.smart = Some(crate::smart_shuffle::Mix {
                    source: Page::LikedSongs,
                    context_uri: "spotify:user:demo:collection".into(),
                    seed: None,
                    state: crate::smart_shuffle::State::Ready(std::sync::Arc::new(entries)),
                    without_additions: false,
                    play_when_ready: false,
                    removed: Default::default(),
                    asked_at: std::time::Instant::now(),
                    revision: 1,
                });
                app.open(Page::SmartShuffle);
            }
            "recommendations-denied-before"
            | "recommendations-denied"
            | "recommendations-network"
            | "recommendations-available" => {
                app.open(Page::Home);
                app.settings.home.made_for_you.visible = false;
                app.home.new_releases = Loadable::Loaded(Vec::new());
                app.home.recently_played = Loadable::Loaded(Vec::new());
                app.home.top_artists = Loadable::Loaded(Vec::new());
                app.home.podcasts.clear();
                app.home.top_tracks = Loadable::Loaded((0..3).map(track).collect());
                app.settings.home.recommendations.visible = true;
                if surface == "recommendations-available" {
                    app.home.recommendations = Loadable::Loaded((3..6).map(track).collect());
                } else if surface == "recommendations-denied-before" {
                    // Reference fixture for the old, unhandled HTTP 404 state.
                    app.home.recommendations = Loadable::Failed("Not Found".into());
                } else {
                    app.home.recommendations = Loadable::Loading;
                    let error = if surface == "recommendations-network" {
                        crate::api::ApiError::Network("connection interrupted".into())
                    } else {
                        crate::api::ApiError::Status {
                            status: 404,
                            message: "Not Found".into(),
                        }
                    };
                    app.receive_recommendations(Err(error));
                }
            }
            "artist-about" => {
                app.artist_biographies.insert(
                    artist(0).uri,
                    "Simon Green has made music as Bonobo since 1999, first in Brighton and later in Los Angeles, mixing slow drums, strings and field recordings with the pulse of the dance floor. ".repeat(5),
                );
            }
            "artist-upcoming" => {
                app.artist_prereleases.insert(
                    artist(0).uri,
                    crate::prerelease::UpcomingRelease {
                        uri: "spotify:prerelease:08LfxqlFRyEpd5h32mB8ho".into(),
                        name: "A new chapter".into(),
                        images: image(1),
                        release_unix: Timestamp::now().as_second() + 14 * 86400,
                    },
                );
            }
            "spotify-access-missing" | "spotify-access-authorizing" => {
                app.local_ready = false;
                app.local_playback = if surface == "spotify-access-missing" {
                    crate::backend::LocalPlayback::Unavailable
                } else {
                    crate::backend::LocalPlayback::Authorizing
                };
                app.friends = Loadable::Loaded(Vec::new());
            }
            "soloist-audio" => {
                app.soloist_audio = true;
                app.settings.player_bar_vis = crate::settings::PlayerBarVis::Spectrum;
                app.tap.push(&demo_sound(), 1.0);
            }
            "soloist-onboarding" => {
                app.soloist_onboarding = crate::settings::SoloistOnboarding::Setup;
            }
            "soloist-settled" => app.soloist_settled = true,
            "soloist-optional" => app.soloist_setup_optional = true,
            "soloist-home" => app.open(Page::Home),
            // Past the waits that change what a step says.
            "soloist-slow" => {
                let long_ago = std::time::Duration::from_secs(120);
                if let Some(past) = std::time::Instant::now().checked_sub(long_ago) {
                    app.soloist_status_at = past;
                }
            }
            "soloist-setup"
            | "soloist-starting"
            | "soloist-downloading"
            | "soloist-download-unknown"
            | "soloist-pairing"
            | "soloist-ready"
            | "soloist-verifying"
            | "soloist-playing"
            | "soloist-needs-key"
            | "soloist-reconnecting"
            | "soloist-error"
            | "soloist-bad-build" => {
                use crate::soloist::{Failure, Status};
                if surface != "soloist-playing" {
                    app.open(Page::Settings);
                }
                app.settings.soloist_enabled = surface != "soloist-setup";
                app.soloist_settled = surface != "soloist-verifying";
                app.soloist_status = match surface {
                    "soloist-starting" => Status::Starting,
                    "soloist-needs-key" => Status::NeedsKey,
                    "soloist-download-unknown" => Status::Downloading {
                        received: 0,
                        total: 0,
                    },
                    "soloist-reconnecting" => {
                        app.soloist_retry_at =
                            Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
                        Status::Failed(Failure::Stopped)
                    }
                    "soloist-downloading" => Status::Downloading {
                        received: 8_000_000,
                        total: 14_000_000,
                    },
                    "soloist-pairing" => Status::Pairing {
                        name: "Spotifast Soloist (12345678)".into(),
                        version: "1.3.10".into(),
                    },
                    "soloist-ready" | "soloist-playing" | "soloist-verifying" => {
                        app.soloist_device_id =
                            (surface != "soloist-verifying").then(|| "demo-soloist".into());
                        if surface == "soloist-playing" {
                            let device = Device {
                                id: app.soloist_device_id.clone(),
                                name: "Spotifast Soloist (12345678)".into(),
                                kind: "speaker".into(),
                                is_active: true,
                                volume_percent: Some(62),
                                supports_volume: Some(true),
                                ..Default::default()
                            };
                            for other in &mut app.devices {
                                other.is_active = false;
                            }
                            app.devices.push(device.clone());
                            app.selected_device = device.id.clone();
                            if let Some(remote) = &mut app.remote {
                                remote.state.device = Some(device);
                            }
                        }
                        Status::Ready {
                            name: "Spotifast Soloist (12345678)".into(),
                            version: "1.3.10".into(),
                            expires: crate::soloist::install::now()
                                + 75 * crate::soloist::install::DAY,
                        }
                    }
                    "soloist-error" => Status::Failed(Failure::NotReady),
                    "soloist-bad-build" => Status::Failed(Failure::BadBuild),
                    _ => Status::Off,
                };
                if surface == "soloist-playing"
                    && let Some(now) = app.now_playing()
                {
                    app.soloist_streams.push(crate::soloist::quality::Stream {
                        uri: now.uri,
                        codec: "flac".into(),
                        bitrate: 1_400_000,
                        average_bitrate: 1_655_066,
                        sample_rate: 44_100,
                        sample_format: "32-bit-float-pcm".into(),
                        output: "32-bit-float-pcm, 44100 Hz".into(),
                        normalization: "album".into(),
                        gain_db: Some(-4.7),
                    });
                }
            }
            "prerelease-light-artwork" => {
                for page in app.album_pages.values_mut() {
                    if let Some(data) = &mut page.prerelease {
                        data.color = Some([255, 255, 255]);
                    }
                }
            }
            "presaved" => {
                for page in app.album_pages.values_mut() {
                    if let Some(data) = &mut page.prerelease {
                        data.saved = Some(true);
                    }
                }
            }
            "library-list"
            | "library-list-narrow"
            | "library-list-wide"
            | "library-grid"
            | "library-grid-narrow"
            | "library-grid-wide" => {
                app.settings.sidebar_grid = surface.starts_with("library-grid");
                app.settings.art_expanded = false;
                app.settings.sidebar_width = if surface.ends_with("-narrow") {
                    230.0
                } else if surface.ends_with("-wide") {
                    600.0
                } else {
                    380.0
                };
            }
            "library-by-you" => app.settings.library_by_you = true,
            "library-downloaded" => {
                app.backend.downloads().preset("demo", downloads());
                app.settings.library_downloaded = true;
            }
            "library-by-you-empty" => {
                app.settings.library_by_you = true;
                app.library.filter = "No matching playlist".into();
            }
            "queue" => app.show_queue_panel = true,
            "now-playing" => {
                app.lyrics_uri = app.now_playing().map(|now| now.uri);
                app.lyrics = Loadable::Loaded(Some(sample_lyrics()));
                app.now_playing_open = true;
            }
            "friends" => {
                app.show_friends_panel = true;
                app.friends = Loadable::Loaded(demo_friends());
            }
            "playing-next" => {
                app.show_queue_panel = true;
                if let Loadable::Loaded(queue) = &app.queue {
                    app.manual_queue = queue
                        .queue
                        .iter()
                        .take(6)
                        .map(|item| item.uri().to_string())
                        .collect();
                }
                // Local playback is the only target that can be reordered
                // or inserted into positionally; simulate it active so the
                // drag-to-reorder behaviour is reviewable here. Carry over
                // the displayed track's own metadata rather than a bare
                // default, so the player bar and top bar render the same
                // as without this override.
                play_here(app);
                app.local.playback = crate::player::Playback::Paused;
            }
            "player-bar-spectrum" | "player-bar-waveform" => {
                app.settings.player_bar_vis = if surface == "player-bar-spectrum" {
                    crate::settings::PlayerBarVis::Spectrum
                } else {
                    crate::settings::PlayerBarVis::Waveform
                };
                play_here(app);
                app.local.playback = crate::player::Playback::Playing;
                app.tap.push(&demo_sound(), 1.0);
                // Read the cover's colours, as a change of song does, so the
                // visualizer draws in them.
                if let Some(now) = app.now_playing() {
                    app.tint_for(now.art_small.or(now.art_url).as_deref());
                }
            }
            "player-bar-playing-pending" => {
                play_here(app);
                app.local.playback = crate::player::Playback::Playing;
                app.demo_hold_play();
            }
            // The sign-in card and the card while the session connects.
            "signed-out" => {
                app.auth = AuthStatus::SignedOut;
                app.user = None;
            }
            "connecting" => {
                app.auth = AuthStatus::Connecting;
                app.user = None;
            }
            // The sign-in card for someone signing in again with their app,
            // and each way Spotify can turn a sign-in down.
            "sign-in-returning" => {
                app.auth = AuthStatus::SignedOut;
                app.user = None;
                app.settings.web_client_id = Some(DEMO_CLIENT_ID.into());
            }
            "sign-in-malformed" => {
                app.auth = AuthStatus::SignedOut;
                app.user = None;
                app.settings.web_client_id = Some("developer.spotify.com/dashboard".into());
            }
            "sign-in-shared-retired" | "sign-in-unknown-client" | "sign-in-not-allowed" => {
                use crate::backend::SignInProblem;
                app.auth = AuthStatus::Refused(match surface {
                    "sign-in-shared-retired" => SignInProblem::SharedRetired,
                    "sign-in-unknown-client" => SignInProblem::UnknownClient,
                    _ => SignInProblem::AccountNotAllowed,
                });
                app.user = None;
                if surface != "sign-in-shared-retired" {
                    app.settings.web_client_id = Some(DEMO_CLIENT_ID.into());
                }
            }
            // Settings for a listener still on the shared grant from before
            // 0.14.2, and for one using their own app.
            "shared-grant" => app.shared_grant = true,
            "own-app" => {
                app.settings.web_client_id = Some(DEMO_CLIENT_ID.into());
                app.web_app = Some(DEMO_CLIENT_ID.into());
            }
            "waiting-for-browser" => {
                app.auth = AuthStatus::WaitingForBrowser {
                    url: "https://accounts.spotify.com/authorize".into(),
                };
                app.user = None;
            }
            "recents" => {
                app.show_queue_panel = true;
                app.queue_tab = QueueTab::Recents;
            }
            // Deterministic panel states for translation and layout reviews.
            "queue-empty" | "queue-loading" | "queue-error" => {
                app.show_queue_panel = true;
                app.queue = match surface {
                    "queue-loading" => Loadable::Loading,
                    "queue-error" => Loadable::Failed("Connection interrupted".into()),
                    _ => Loadable::Loaded(Queue::default()),
                };
            }
            "recents-empty" | "recents-loading" | "recents-error" => {
                app.show_queue_panel = true;
                app.queue_tab = QueueTab::Recents;
                app.recents.items.clear();
                app.recents_view = std::sync::Arc::from([]);
                app.recents.complete = true;
                app.recents.loaded_once = true;
                app.recents.loading = surface == "recents-loading";
                app.recents.error =
                    (surface == "recents-error").then(|| "Connection interrupted".into());
            }
            "collection-loading" => match app.page().clone() {
                Page::Playlist(id) => {
                    app.playlist_pages.get_mut(&id).unwrap().playlist = Loadable::Loading
                }
                Page::Album(id) => app.album_pages.get_mut(&id).unwrap().album = Loadable::Loading,
                Page::Artist(id) => {
                    app.artist_pages.get_mut(&id).unwrap().artist = Loadable::Loading
                }
                Page::Show(id) => app.show_pages.get_mut(&id).unwrap().show = Loadable::Loading,
                _ => {}
            },
            "lyrics-follow"
            | "lyrics-empty"
            | "lyrics-loading"
            | "lyrics-error"
            | "lyrics-instrumental"
            | "lyrics-no-playback" => {
                app.show_lyrics_panel = true;
                app.lyrics_uri = app.now_playing().map(|now| now.uri);
                app.lyrics_following = false;
                app.lyrics = match surface {
                    "lyrics-empty" => Loadable::Loaded(None),
                    "lyrics-loading" => Loadable::Loading,
                    "lyrics-error" => Loadable::Failed("Connection interrupted".into()),
                    _ => {
                        let mut lyrics = sample_lyrics();
                        lyrics.instrumental = surface == "lyrics-instrumental";
                        Loadable::Loaded(Some(lyrics))
                    }
                };
                if surface == "lyrics-no-playback" {
                    app.remote = None;
                }
            }
            "devices" => app.show_devices = true,
            // Home while Spotify has yet to answer for its shelves.
            "home-loading" => {
                app.home.recently_played = Loadable::Loading;
                app.home.top_artists = Loadable::Loading;
                app.home.made_for_you = Loadable::Loading;
                app.home.top_mixes = Loadable::NotLoaded;
            }
            // The device picker's audio outputs, as fastframe-audio lists
            // them on Windows.
            "audio-outputs" => {
                app.show_devices = true;
                app.output_devices = Loadable::Loaded(demo_outputs());
            }
            "sonos-idle" => sonos_devices(app, false),
            "sonos-active" => sonos_devices(app, true),
            // The phone plays instead of the speaker, for captures of how
            // remote playback names and draws the playing device.
            "phone-playing" => {
                for device in &mut app.devices {
                    device.is_active = device.kind == "smartphone";
                }
                if let Some(remote) = &mut app.remote {
                    remote.state.device =
                        app.devices.iter().find(|device| device.is_active).cloned();
                }
            }
            "cast-idle" => cast_devices(app, false),
            "cast-connecting" => cast_devices(app, true),
            // These paired states capture both outcomes of the collection
            // Shuffle click for the PR visual comparison.
            "shuffle-selected" => {
                app.apply(Action::SetShuffle(true), &egui::Context::default());
            }
            "shuffle-started" => {
                app.apply(
                    Action::ShufflePlay("spotify:playlist:pl0".into()),
                    &egui::Context::default(),
                );
            }
            // Two local files in `playlist:pl1`, its third and fifth rows,
            // and no local files folder: both are unavailable.
            "local-rows" => demo_local_rows(app),
            // The same rows, and a local files folder of 128 songs that holds
            // the third row's file but not the fifth's.
            "local-files" => {
                demo_local_rows(app);
                app.settings.local_folders = vec!["/home/you/Music".into()];
                let mut uris: std::collections::HashMap<String, std::path::PathBuf> = (0..127)
                    .map(|n| {
                        (
                            format!("spotify:local:Demo:Demo:Song+{n}:180"),
                            format!("/home/you/Music/Song {n}.mp3").into(),
                        )
                    })
                    .collect();
                uris.insert(
                    crate::app::local_file_key(DEMO_LOCAL_FOUND),
                    "/home/you/Music/Kitchen Demo.mp3".into(),
                );
                app.local_files = Some((
                    vec!["/home/you/Music".into()],
                    std::sync::Arc::new(uris.into()),
                ));
            }
            "rtl" => {
                if let Some(page) = app.playlist_pages.get_mut("pl1") {
                    for (item, &(title, artist, album)) in
                        page.items.items.iter_mut().zip(RTL_TRACKS)
                    {
                        if let Some(PlayableItem::Track(track)) = &mut item.item {
                            track.name = title.into();
                            if let Some(first) = track.artists.first_mut() {
                                first.name = artist.into();
                            }
                            if let Some(album_ref) = &mut track.album {
                                album_ref.name = album.into();
                            }
                        }
                    }
                    page.items.revision += 1;
                }
            }
            "german" => {
                app.settings.language =
                    crate::settings::LanguageChoice::Locale(crate::i18n::Locale::German);
                app.locale = crate::i18n::Locale::German;
            }
            "update" => {
                app.update = Some(crate::updates::Release {
                    version: "0.7.1".into(),
                    url: "https://spotifast.rocks/download/".into(),
                    published_at: None,
                });
            }
            // The update window with a download ready to install.
            "update-ready" => {
                let installation = crate::updates::Installation {
                    executable: "/opt/spotifast/spotifast".into(),
                    kind: crate::updates::Kind::Portable,
                };
                app.update = Some(crate::updates::Release {
                    version: "0.18.0".into(),
                    url: "https://github.com/crmne/spotifast/releases/tag/v0.18.0".into(),
                    published_at: None,
                });
                app.update_support = Some(Ok(installation.clone()));
                app.update_download = crate::updates::DownloadState::Ready(Box::new(
                    crate::updates::Prepared::sample(installation, "0.18.0"),
                ));
                app.show_update = true;
            }
            // One area of Settings, such as settings-sound.
            name if crate::ui::settings::Area::from_demo(name).is_some() => {
                app.settings_area = crate::ui::settings::Area::from_demo(name).unwrap_or_default();
            }
            // Settings filtered down to the automatic update switch.
            "settings-updates" => {
                app.demo_settings_filter = Some("Update automatically".into());
            }
            // The update window of a copy that can't update itself, for
            // each way Spotifast is installed.
            "update-aur" | "update-homebrew" | "update-apt" | "update-copr" | "update-nixos"
            | "update-deb" | "update-flatpak" | "update-appimage" => {
                use crate::updates::{Manager, Notice, Origin, Route};
                let version = "0.18.0";
                let file = |name: &str| {
                    format!(
                        "https://github.com/crmne/spotifast/releases/download/v{version}/{name}"
                    )
                };
                let managed = |manager, command: Option<&str>| Route::Managed {
                    manager,
                    command: command.map(str::to_owned),
                };
                let route = match surface {
                    "update-aur" => Some(managed(Manager::Aur, Some("yay -Syu spotifast-bin"))),
                    "update-homebrew" => Some(managed(
                        Manager::HomebrewCask,
                        Some("brew upgrade --cask spotifast"),
                    )),
                    "update-apt" => Some(managed(
                        Manager::Apt,
                        Some("sudo apt update && sudo apt install --only-upgrade spotifast"),
                    )),
                    "update-copr" => Some(Route::Repository { from: Origin::Copr }),
                    "update-nixos" => Some(managed(Manager::Nix, None)),
                    "update-deb" => Some(Route::Repository {
                        from: Origin::Download,
                    }),
                    "update-flatpak" => Some(Route::FlatpakBundle {
                        download: file("spotifast-v0.18.0-x86_64.flatpak"),
                        command:
                            "flatpak install --user ~/Downloads/spotifast-v0.18.0-x86_64.flatpak"
                                .into(),
                    }),
                    _ => None,
                };
                let reason = if route.is_none() {
                    crate::updates::Unsupported::NotWritable
                } else {
                    crate::updates::Unsupported::NotPortable
                };
                app.update = Some(crate::updates::Release {
                    version: version.into(),
                    url: format!("https://github.com/crmne/spotifast/releases/tag/v{version}"),
                    published_at: None,
                });
                app.update_support = Some(Err(Notice {
                    reason: reason.to_string(),
                    route,
                }));
                app.show_update = true;
            }
            "personal-app" => app.dialog = Some(Dialog::PersonalAppIntro),
            "slow-banner" => app.slow_banner = true,
            "audio-key-banner" => app.audio_key_banner = true,
            "many-devices" => {
                app.show_devices = true;
                app.devices.extend((0..40).map(|index| Device {
                    id: Some(format!("speaker-{index}")),
                    name: format!("Speaker {index:02}"),
                    kind: "speaker".into(),
                    ..Default::default()
                }));
            }
            "shortcuts" => app.dialog = Some(Dialog::Shortcuts),
            // Songs, a playlist and an album at every stage of downloading.
            "downloads" => app.backend.downloads().preset("demo", downloads()),
            "downloads-remove" => {
                app.backend.downloads().preset("demo", downloads());
                app.dialog = Some(Dialog::ConfirmRemoveDownloads);
            }
            "premium" => app.dialog = Some(Dialog::PremiumNeeded),
            "edit" => {
                app.dialog = Some(Dialog::EditPlaylist {
                    id: "pl1".into(),
                    name: "Long Way Home".into(),
                    description: "Songs for the road".into(),
                    public: Some(false),
                    collaborative: Some(false),
                    cover: Default::default(),
                });
            }
            "create" => {
                app.dialog = Some(Dialog::CreatePlaylist {
                    name: "Autumn drives".into(),
                    public: false,
                    add_uris: vec!["spotify:track:trk1".into()],
                })
            }
            "duplicate" => {
                app.dialog = Some(Dialog::ConfirmPlaylistDuplicates {
                    position: None,
                    playlist_id: "pl1".into(),
                    playlist_name: "Long Way Home".into(),
                    items: vec![PlayableItem::Track(track(1))],
                    duplicate_uris: vec!["spotify:track:trk1".into()],
                })
            }
            // A Spotify mix whose songs carry only the epoch Spotify stamps on
            // dates it never recorded.
            "undated-mix" => {
                if let Some(page) = app.playlist_pages.get_mut("pl0") {
                    for item in &mut page.items.items {
                        item.added_at = Some("1970-01-01T00:00:00Z".into());
                    }
                }
            }
            "light" => {
                app.settings.theme = crate::settings::ThemeChoice::Light;
                app.actions.push(Action::SettingsChanged);
            }
            "dark" => {
                app.settings.theme = crate::settings::ThemeChoice::Dark;
                app.actions.push(Action::SettingsChanged);
            }
            // The credits dialog of the playing song.
            "credits" => {
                use crate::credits::{CreditGroup, CreditPerson, TrackCredits};
                let person = |name: &str, artist: Option<&str>, roles: &[&str]| CreditPerson {
                    name: name.into(),
                    uri: artist.map(|id| format!("spotify:artist:{id}")),
                    roles: roles.iter().map(|role| role.to_string()).collect(),
                };
                let group = |title: &str, people| CreditGroup {
                    title: title.into(),
                    people,
                };
                let uri = "spotify:track:trk0".to_string();
                app.track_credits.insert(
                    uri.clone(),
                    Loadable::Loaded(TrackCredits {
                        groups: vec![
                            group(
                                "Performers",
                                vec![person("Bonobo", Some("art0"), &["Main artist"])],
                            ),
                            group(
                                "Writers",
                                vec![
                                    person("Simon Green", None, &["Composer", "Lyricist"]),
                                    person("Jamila Woods", None, &["Lyricist"]),
                                ],
                            ),
                            group("Producers", vec![person("Simon Green", None, &[])]),
                        ],
                        sources: vec!["Ninja Tune".into()],
                    }),
                );
                app.dialog = Some(Dialog::SongCredits {
                    uri,
                    title: "Rosewood".into(),
                });
            }
            // Settings filtered down to the equalizer, with Rock applied.
            "settings-equalizer" => {
                app.demo_settings_filter = Some("Equalizer".into());
                app.settings.eq_on = true;
                app.settings.eq_bands_db = crate::eq::PRESETS[13].bands_db;
            }
            // An episode playing on this computer at one and a half times.
            "podcast-speed" => {
                app.settings.podcast_speed = 150;
                play_episode_here(app);
            }
            // Music on this computer with a sleep timer running.
            "sleep-timer" => {
                play_here(app);
                app.local.playback = crate::player::Playback::Paused;
                app.mix.set_sleep(Some(crate::crossfade::Sleep::At(
                    std::time::Instant::now() + std::time::Duration::from_secs(30 * 60),
                )));
            }
            // Settings filtered down to crossfade, set to four seconds.
            "settings-crossfade" => {
                app.demo_settings_filter = Some("Crossfade".into());
                app.settings.crossfade_seconds = 4;
            }
            // Follow system on a desktop fixed light or dark (Linux), for
            // shots of the light and dark mode themes.
            "system-light" | "system-dark" => {
                app.settings.theme = crate::settings::ThemeChoice::System;
                app.settings.custom_theme = None;
                #[cfg(target_os = "linux")]
                {
                    app.system_appearance = Some(crate::appearance::SystemAppearance::fixed(
                        surface == "system-dark",
                    ));
                }
                app.actions.push(Action::SettingsChanged);
            }
            "song-top-result" => {
                if let Loadable::Loaded(results) = &mut app.search.results {
                    results.artists = None;
                }
            }
            "finite-playlist" => {
                if let Some(page) = app.playlist_pages.get_mut("pl1") {
                    let seed = page.items.items.clone();
                    page.items.items = seed.iter().cycle().take(50).cloned().collect();
                    page.items.total = Some(1000);
                    page.items.next_offset = Some(50);
                    page.items.revision += 1;
                    if let Some(playlist) = page.playlist.get_mut() {
                        playlist.tracks = Some(crate::api::models::TrackCount { total: 1000 });
                    }
                }
            }
            "focus" => app.settings.sidebar_visible = false,
            // A cold start: no device is playing anything, and all the app
            // has is the song the last session ended on.
            "resume" => {
                app.remote = None;
                app.resume_context = Some("spotify:playlist:pl1".into());
                app.resume_track = Some("spotify:track:trk0".into());
                app.resume_position_ms = 19_566;
            }
            // The same cold start, one press of Next in: the song moved on
            // and nothing started playing.
            "resume-next" => {
                app.remote = None;
                app.resume_context = Some("spotify:playlist:pl1".into());
                app.resume_track = Some("spotify:track:trk0".into());
                app.resume_position_ms = 19_566;
                app.actions.push(Action::Next);
            }
            "lyrics-art" => {
                app.lyrics = Loadable::Loaded(Some(sample_lyrics()));
                play_here(app);
                app.local.playback = crate::player::Playback::Playing;
            }
            // Lyrics with the clock running from just before a line change,
            // then an instrumental gap, for watching them move.
            "lyrics-motion" => {
                let mut lyrics = sample_lyrics();
                lyrics.lines.truncate(9);
                let line = |at_ms, text: &str| crate::lyrics::Line {
                    at_ms: Some(at_ms),
                    text: text.to_owned(),
                    words: Vec::new(),
                };
                lyrics.lines.push(line(95_000, ""));
                lyrics
                    .lines
                    .push(line(104_000, "The stars come out to see us through"));
                lyrics.lines.push(line(
                    110_500,
                    "Still the night is wide and the road is long",
                ));
                // As Spotify sends one: a line for each line, empty where
                // there is nothing to translate.
                let translated = lyrics.lines.iter().map(|line| match line.text.as_str() {
                    "" => String::new(),
                    "And there's nowhere I would rather be" => {
                        "E não há lugar onde eu preferisse estar".into()
                    }
                    "Coffee going cold in the cup holder" => {
                        "O café esfriando no porta-copos".into()
                    }
                    _ => "A noite é larga e a estrada é longa".into(),
                });
                lyrics.translation = Some(crate::lyrics::Translation {
                    language: "pt".into(),
                    lines: translated.collect(),
                });
                app.lyrics_uri = app.now_playing().map(|now| now.uri);
                app.lyrics = Loadable::Loaded(Some(lyrics));
                app.lyrics_following = true;
                play_here(app);
                app.local.playback = crate::player::Playback::Playing;
                app.local.position_ms = 83_000;
                app.local.position_at = Some(std::time::Instant::now());
            }
            "eq" => {
                app.settings.eq_on = true;
                app.settings.eq_bands_db = crate::eq::PRESETS[13].bands_db;
            }
            // A headphone correction saved as a preset, and in use.
            "eq-user-presets" => {
                let bands_db = [1.2, 0.0, -1.9, -2.0, 0.0, 1.6, 1.6, 2.6, 0.0, -4.4];
                app.settings.eq_user_presets = vec![crate::settings::UserEqPreset {
                    name: "AirPods".into(),
                    preamp_db: -3.0,
                    bands_db,
                }];
                app.settings.eq_on = true;
                app.settings.eq_preamp_db = -3.0;
                app.settings.eq_bands_db = bands_db;
            }
            "art" => app.settings.art_expanded = true,
            "folders" => {
                use crate::player::RootlistEntry;
                let uri = |index: usize| format!("spotify:playlist:pl{index}");
                app.rootlist = vec![
                    RootlistEntry::FolderStart {
                        id: "f1".into(),
                        name: "Focus".into(),
                    },
                    RootlistEntry::Playlist(uri(1)),
                    RootlistEntry::Playlist(uri(2)),
                    RootlistEntry::FolderEnd,
                    RootlistEntry::FolderStart {
                        id: "f2".into(),
                        name: "Weekend".into(),
                    },
                    RootlistEntry::Playlist(uri(3)),
                    RootlistEntry::FolderEnd,
                    RootlistEntry::Playlist(uri(4)),
                    RootlistEntry::Playlist(uri(5)),
                ];
                app.collapsed_folders = vec!["f2".into()];
            }
            "windows-taskbar" => app.demo_windows_controls = true,
            "start-in-tray" => {
                app.autostart = Some(fastframe_autostart::State::On(
                    fastframe_autostart::Start::Hidden,
                ));
            }
            "compact" => {
                app.settings.sidebar_compact = true;
                app.settings.tracklist_compact = true;
            }
            "pins" => {
                app.settings.pinned_contexts =
                    vec!["spotify:playlist:pl2".into(), "spotify:playlist:pl4".into()];
            }
            "sorted" => {
                app.table_sorts.insert(
                    Page::Playlist("pl1".into()),
                    crate::model::TableSort {
                        column: crate::model::SortColumn::Added,
                        ascending: false,
                    },
                );
            }
            "lyrics" | "lyrics-fullscreen" => {
                app.lyrics_uri = app.now_playing().map(|now| now.uri);
                app.lyrics = Loadable::Loaded(Some(sample_lyrics()));
                app.lyrics_following = true;
                app.show_lyrics_panel = true;
                if surface == "lyrics-fullscreen" {
                    app.actions.push(Action::SetLyricsFullscreen(true));
                }
            }
            // Full-screen lyrics drawn in the window as it is, for shots at
            // a chosen size, which a real full screen would override.
            "lyrics-fullscreen-view" | "lyrics-fullscreen-instrumental" => {
                app.lyrics_uri = app.now_playing().map(|now| now.uri);
                let mut lyrics = sample_lyrics();
                lyrics.instrumental = surface == "lyrics-fullscreen-instrumental";
                app.lyrics = Loadable::Loaded(Some(lyrics));
                app.lyrics_following = true;
                app.show_lyrics_panel = true;
                app.lyrics_fullscreen = Some(false);
            }
            // Emoji in titles, artists, playlist names and lyrics: joined
            // sequences, skin tones, flags and keycaps. Give it after
            // `lyrics` to put emoji in the words too.
            "emoji" => {
                let titles = [
                    ("Road Trip 🚗💨", "The Wanderers 🌵"),
                    ("Family 👨‍👩‍👧 Sunday", "Kasia 👋🏽"),
                    ("🇮🇹 Estate", "Nove 9️⃣"),
                    ("Heartbeat ❤️‍🔥", "Pulse"),
                    ("Rainbow 🏳️‍🌈 Parade", "Colours ✨"),
                    ("Night Drive 🌙", "Neon 🎧"),
                ];
                let rename = |track: &mut Track, (title, artist): (&str, &str)| {
                    track.name = title.to_string();
                    if let Some(first) = track.artists.first_mut() {
                        first.name = artist.to_string();
                    }
                };
                if let Some(page) = app.playlist_pages.get_mut("pl1") {
                    for (entry, names) in page.items.items.iter_mut().zip(titles) {
                        if let Some(PlayableItem::Track(track)) = &mut entry.item {
                            rename(track, names);
                        }
                    }
                    page.items.revision += 1;
                }
                if let Loadable::Loaded(queue) = &mut app.queue {
                    for (item, names) in queue.queue.iter_mut().zip(titles) {
                        if let PlayableItem::Track(track) = item {
                            rename(track, names);
                        }
                    }
                }
                if let Some(remote) = &mut app.remote
                    && let Some(PlayableItem::Track(track)) = &mut remote.state.item
                {
                    rename(track, titles[0]);
                }
                if let Some(track) = app.track_cache.get_mut("trk0") {
                    rename(track, titles[0]);
                }
                if let Loadable::Loaded(playlists) = &mut app.library.playlists {
                    let names = ["☕ Morning", "Gym 💪🏿", "🎄 Christmas"];
                    for (playlist, name) in playlists.iter_mut().skip(3).zip(names) {
                        playlist.name = name.to_string();
                    }
                }
                // Text fields: the top bar's search and, with `create`, the
                // new playlist's name.
                app.search.query = "road trip 🚗".into();
                if let Some(Dialog::CreatePlaylist { name, .. }) = &mut app.dialog {
                    *name = "Autumn drives 🍂🚗".into();
                }
                if let Loadable::Loaded(Some(lyrics)) = &mut app.lyrics {
                    let marks = ["🌃", "🪟", "📻", "🛣️", "⛽", "🗺️", "🌌", "🥰"];
                    for (line, mark) in lyrics.lines.iter_mut().zip(marks.iter().cycle()) {
                        line.text = format!("{} {mark}", line.text);
                    }
                }
            }
            // Titles in scripts the interface font does not cover.
            "scripts" => {
                let titles = [
                    ("\u{591c}\u{306b}\u{99c6}\u{3051}\u{308b}", "YOASOBI"),
                    (
                        "\u{8d77}\u{98ce}\u{4e86}",
                        "\u{4e70}\u{8fa3}\u{6912}\u{4e5f}\u{7528}\u{5238}",
                    ),
                    (
                        "\u{bd04}\u{c5ec}\u{b984}\u{ac00}\u{c744}\u{aca8}\u{c6b8} (Still Life)",
                        "BIGBANG",
                    ),
                    (
                        "\u{6253}\u{4e0a}\u{82b1}\u{706b}",
                        "DAOKO, \u{7c73}\u{6d25}\u{7384}\u{5e2b}",
                    ),
                    (
                        "\u{5149}\u{5e74}\u{4e4b}\u{5916}",
                        "G.E.M. \u{9093}\u{7d2b}\u{68cb}",
                    ),
                    ("\u{bc24}\u{d3b8}\u{c9c0}", "IU"),
                    ("Lemon", "\u{7c73}\u{6d25}\u{7384}\u{5e2b}"),
                    (
                        "\u{7ea2}\u{8272}\u{9ad8}\u{8ddf}\u{978b}",
                        "\u{8521}\u{5065}\u{96c5}",
                    ),
                ];
                let rename = |track: &mut Track, (title, artist): (&str, &str)| {
                    track.name = title.to_string();
                    track.artists = vec![ArtistRef {
                        id: None,
                        name: artist.to_string(),
                        uri: None,
                    }];
                };
                if let Some(page) = app.playlist_pages.get_mut("pl1") {
                    for (entry, names) in page.items.items.iter_mut().zip(titles) {
                        if let Some(PlayableItem::Track(track)) = &mut entry.item {
                            rename(track, names);
                        }
                    }
                }
                if let Loadable::Loaded(queue) = &mut app.queue {
                    for (item, names) in queue.queue.iter_mut().zip(titles) {
                        if let PlayableItem::Track(track) = item {
                            rename(track, names);
                        }
                    }
                }
                if let Some(remote) = &mut app.remote
                    && let Some(PlayableItem::Track(track)) = &mut remote.state.item
                {
                    rename(track, titles[0]);
                }
                if let Some(track) = app.track_cache.get_mut("trk0") {
                    rename(track, titles[0]);
                }
                if let Loadable::Loaded(playlists) = &mut app.library.playlists {
                    let names = [
                        "\u{901a}\u{52e4}\u{306e}BGM",
                        "\u{7761}\u{524d}\u{6b4c}\u{5355}",
                        "\u{cd9c}\u{adfc}\u{ae38} \u{d50c}\u{b808}\u{c774}\u{b9ac}\u{c2a4}\u{d2b8}",
                    ];
                    for (playlist, name) in playlists.iter_mut().skip(3).zip(names) {
                        playlist.name = name.to_string();
                    }
                }
            }
            // A Spotify app of one's own, in use.
            "faster" => {
                let id = "8f2c1d0e4a6b4c3d9e7f5a1b2c3d4e5f".to_string();
                app.settings.web_client_id = Some(id.clone());
                app.web_app = Some(id);
            }
            _ => {}
        }
    }
    // Fixtures assign panel flags directly, bypassing the toggles' mutual
    // exclusion: the queue wins, so staged states never show both panels.
    if app.show_queue_panel {
        app.show_lyrics_panel = false;
    }
}

#[cfg(test)]
mod tests;
