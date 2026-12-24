//! Running Spotifast's smart shuffle: gather the list and its station, mix
//! them with [`crate::smart_shuffle`], play the result and keep it honest.

use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::smart_shuffle::{Entry, Mix, State};

/// How long the station is waited for before the list is mixed without it.
const STATION_WAIT: Duration = Duration::from_secs(12);
/// How long the rest of the list is waited for.
const LIST_WAIT: Duration = Duration::from_secs(120);

/// The list's songs, or that they are still on the way.
enum Rows {
    Loading,
    All(Vec<Track>),
    Failed(String),
}

impl App {
    /// Starts a mix of a playlist or Liked Songs and shows its page.
    pub(super) fn start_smart_shuffle(&mut self, source: Page, play: bool) {
        let context_uri = match &source {
            Page::Playlist(id) => format!("spotify:playlist:{id}"),
            Page::LikedSongs => match &self.user {
                Some(user) => format!("spotify:user:{}:collection", user.id),
                None => return,
            },
            _ => return,
        };
        self.load_generation = self.load_generation.wrapping_add(1);
        self.smart = Some(Mix {
            source: source.clone(),
            context_uri,
            seed: None,
            state: State::Gathering,
            without_additions: false,
            play_when_ready: play,
            removed: Default::default(),
            asked_at: Instant::now(),
            revision: self.load_generation,
        });
        self.ensure_loaded(source);
        self.open(Page::SmartShuffle);
    }

    pub(super) fn shuffle_again(&mut self) {
        if let Some(mix) = &self.smart {
            let source = mix.source.clone();
            self.start_smart_shuffle(source, true);
        }
    }

    /// The rows of the list being mixed, asking for more until it has all.
    fn smart_rows(&mut self, source: &Page) -> Rows {
        match source {
            Page::Playlist(id) => {
                let Some(page) = self.playlist_pages.get(id) else {
                    return Rows::Loading;
                };
                if let Some(error) = &page.items.error {
                    return Rows::Failed(error.clone());
                }
                if page.items.is_complete() {
                    let playlist = format!("spotify:playlist:{id}");
                    let songs = page
                        .items
                        .items
                        .iter()
                        .filter_map(|item| match item.playable() {
                            Some(PlayableItem::Track(track)) => Some(track.clone()),
                            _ => None,
                        })
                        .filter(|track| !self.hidden_in(&playlist, &track.uri))
                        .collect();
                    return Rows::All(songs);
                }
                if page.items.base_offset > 0 && !page.items.loading {
                    let id = id.clone();
                    self.load_playlist_items_at(&id, 0);
                } else if page.items.can_load_more() {
                    let source = source.clone();
                    self.load_more(source);
                }
                Rows::Loading
            }
            Page::LikedSongs => {
                if self.library.liked.is_complete() {
                    let songs = self
                        .library
                        .liked
                        .loaded()
                        .map(|saved| saved.track.clone())
                        .collect();
                    return Rows::All(songs);
                }
                if let Some(error) = &self.library.liked.error {
                    return Rows::Failed(error.clone());
                }
                if self.library.liked.can_load_more() {
                    self.load_more(Page::LikedSongs);
                } else if !self.library.liked.loading {
                    self.ensure_liked_songs();
                }
                Rows::Loading
            }
            _ => Rows::Failed(String::new()),
        }
    }

    /// Moves a mix along while it gathers, and keeps removed songs out of
    /// this computer's queue once it plays.
    pub(super) fn tick_smart_shuffle(&mut self, ctx: &egui::Context) {
        self.drop_removed_from_queue();
        let Some(mix) = &self.smart else {
            return;
        };
        if !matches!(mix.state, State::Gathering) {
            return;
        }
        // Keep looking while nothing else wakes the window.
        ctx.request_repaint_after(Duration::from_millis(500));
        let (source, asked_at, seed, context_uri) = (
            mix.source.clone(),
            mix.asked_at,
            mix.seed.clone(),
            mix.context_uri.clone(),
        );
        let songs = match self.smart_rows(&source) {
            Rows::All(songs) => songs,
            Rows::Loading if asked_at.elapsed() < LIST_WAIT => return,
            Rows::Loading => {
                let message = gettext(self.locale, "Spotify did not send the whole list in time.");
                return self.fail_smart_shuffle(message.into_owned());
            }
            Rows::Failed(error) => return self.fail_smart_shuffle(error),
        };
        let songs: Vec<Track> = songs
            .into_iter()
            .filter(|track| {
                track.is_playable != Some(false)
                    && (!track.uri.starts_with(LOCAL_URI_PREFIX)
                        || self.local_file(&track.uri).is_some())
            })
            .collect();
        if songs.is_empty() {
            let message = gettext(self.locale, "This list has no songs to play.");
            return self.fail_smart_shuffle(message.into_owned());
        }

        let station_off = matches!(
            self.local_playback,
            LocalPlayback::Unavailable | LocalPlayback::Failed(_)
        );
        let seed = match seed {
            Some(seed) => Some(seed),
            None if station_off => None,
            None => {
                // A playlist has a station of its own; Liked Songs takes one
                // from a song of it.
                let seed = match source {
                    Page::Playlist(_) => Some(context_uri),
                    _ => songs
                        .iter()
                        .filter(|track| util::uri_kind(&track.uri) == Some("track"))
                        .nth(rand::random_range(0..songs.len()) / 2)
                        .map(|track| track.uri.clone()),
                };
                if let Some(seed) = &seed {
                    self.load_radio(seed);
                }
                if let Some(mix) = &mut self.smart {
                    mix.seed.clone_from(&seed);
                }
                seed
            }
        };
        let station = match seed
            .as_deref()
            .and_then(|seed| self.radio_pages.get(seed))
            .map(|page| &page.songs)
        {
            Some(Loadable::Loaded(songs)) => songs.clone(),
            Some(Loadable::Failed(_)) | None => Vec::new(),
            Some(_) if asked_at.elapsed() < STATION_WAIT => return,
            Some(_) => Vec::new(),
        };

        let last_played = self.stats.last_played();
        let entries = crate::smart_shuffle::mix(
            songs,
            station,
            &last_played,
            jiff::Timestamp::now().as_second(),
            &mut rand::rng(),
        );
        self.load_generation = self.load_generation.wrapping_add(1);
        let play = if let Some(mix) = &mut self.smart {
            mix.without_additions = !entries.iter().any(|entry| entry.added);
            mix.state = State::Ready(entries);
            mix.revision = self.load_generation;
            std::mem::take(&mut mix.play_when_ready)
        } else {
            false
        };
        if play {
            self.play_smart_shuffle(0);
        }
    }

    fn fail_smart_shuffle(&mut self, error: String) {
        if let Some(mix) = &mut self.smart {
            mix.state = State::Failed(error);
        }
    }

    /// Plays the mix from the row `index`, in its own order.
    pub(super) fn play_smart_shuffle(&mut self, index: usize) {
        let Some(Mix {
            state: State::Ready(entries),
            context_uri,
            ..
        }) = &self.smart
        else {
            return;
        };
        let uris: Arc<[String]> = entries
            .iter()
            .map(|entry| entry.track.uri.clone())
            .collect();
        let Some(uri) = uris.get(index).cloned() else {
            return;
        };
        for entry in entries {
            if let Some(id) = &entry.track.id {
                self.track_cache
                    .entry(id.clone())
                    .or_insert_with(|| entry.track.clone());
            }
        }
        let context = RowContext::View {
            uris,
            context_uri: context_uri.clone(),
            editable_playlist: None,
        };
        // The list is already in its order: Spotify's shuffle would undo it.
        if self.shuffle_wanted {
            self.actions.push(Action::SetShuffle(false));
        }
        self.actions.push(Action::PlayFromRow {
            context,
            uri,
            index: index as u32,
        });
    }

    /// Takes a mixed-in song out of the mix, and out of this computer's
    /// queue when it is there.
    pub(super) fn remove_from_smart_shuffle(&mut self, uri: String) {
        self.load_generation = self.load_generation.wrapping_add(1);
        let Some(mix) = &mut self.smart else {
            return;
        };
        let State::Ready(entries) = &mut mix.state else {
            return;
        };
        let before = entries.len();
        entries.retain(|entry: &Entry| !(entry.added && entry.track.uri == uri));
        if entries.len() == before {
            return;
        }
        mix.removed.insert(uri);
        mix.revision = self.load_generation;
        self.drop_removed_from_queue();
    }

    /// Removes songs taken out of the mix from the Next up rows of this
    /// computer's queue, one per pass, as each row's place is only known
    /// once the one before it left.
    fn drop_removed_from_queue(&mut self) {
        if !self
            .smart
            .as_ref()
            .is_some_and(|mix| !mix.removed.is_empty())
            || !self.queue_locally_reorderable()
        {
            return;
        }
        let queued = self.queued_rows_len();
        let Some(mix) = &self.smart else {
            return;
        };
        let Loadable::Loaded(queue) = &self.queue else {
            return;
        };
        let Some((index, uri)) = queue
            .queue
            .iter()
            .enumerate()
            .skip(queued)
            .find(|(_, item)| mix.removed.contains(item.uri()))
            .map(|(index, item)| (index, item.uri().to_string()))
        else {
            return;
        };
        if let Loadable::Loaded(queue) = &mut self.queue {
            queue.queue.remove(index);
        }
        let mut removed = std::collections::HashSet::from([uri.clone()]);
        if let Some((earlier, at)) = self.queue_removed.take()
            && at.elapsed() < PLAYBACK_HOLD
        {
            removed.extend(earlier);
        }
        self.queue_removed = Some((removed, Instant::now()));
        self.backend
            .player(PlayerCommand::RemoveNextTrack { index, uri });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::{PlaylistItem, User};
    use crate::paths::AppDirs;
    use crate::settings::Settings;

    fn app(name: &str) -> App {
        let root =
            std::env::temp_dir().join(format!("spotifast-{name}-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut app = App::new(
            &crate::backend::Waker::default(),
            AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        app.backend.set_offline(true);
        app.user = Some(User {
            id: "me".into(),
            ..User::default()
        });
        app
    }

    fn song(name: &str, artist: &str) -> Track {
        Track {
            id: Some(name.into()),
            name: name.into(),
            uri: format!("spotify:track:{name}"),
            artists: vec![ArtistRef {
                id: Some(artist.into()),
                name: artist.into(),
                ..ArtistRef::default()
            }],
            ..Track::default()
        }
    }

    /// A playlist of eight songs, all loaded, with its station resolved.
    fn with_list(app: &mut App) {
        let mut page = PlaylistPage::default();
        page.items.items = (0..8)
            .map(|i| PlaylistItem {
                item: Some(PlayableItem::Track(song(
                    &format!("own{i}"),
                    &format!("artist{i}"),
                ))),
                ..PlaylistItem::default()
            })
            .collect();
        page.items.loaded_once = true;
        page.items.next_offset = None;
        app.playlist_pages.insert("p".into(), page);
        app.local_playback = LocalPlayback::Ready {
            device_id: "here".into(),
        };
        app.radio_pages.insert(
            "spotify:playlist:p".into(),
            crate::model::RadioPage {
                songs: Loadable::Loaded(vec![song("new1", "x"), song("new2", "y")]),
                ..Default::default()
            },
        );
    }

    fn entries(app: &App) -> Vec<Entry> {
        match &app.smart.as_ref().unwrap().state {
            State::Ready(entries) => entries.clone(),
            other => panic!("not ready: {other:?}"),
        }
    }

    #[test]
    fn a_complete_list_is_mixed_played_and_can_lose_its_additions() {
        let mut app = app("smart-shuffle");
        let ctx = egui::Context::default();
        with_list(&mut app);
        app.shuffle_wanted = true;
        app.start_smart_shuffle(Page::Playlist("p".into()), true);
        assert_eq!(app.page(), &Page::SmartShuffle);
        app.actions.clear();
        app.tick_smart_shuffle(&ctx);

        let mixed = entries(&app);
        assert_eq!(mixed.len(), 10);
        assert_eq!(mixed.iter().filter(|entry| entry.added).count(), 2);
        // It plays in its own order, so Spotify's shuffle goes off first.
        assert!(matches!(app.actions[0], Action::SetShuffle(false)));
        let Action::PlayFromRow {
            context: RowContext::View {
                uris, context_uri, ..
            },
            index: 0,
            ..
        } = &app.actions[1]
        else {
            panic!("{:?}", app.actions);
        };
        assert_eq!(uris.len(), 10);
        assert_eq!(context_uri, "spotify:playlist:p");

        // One of the list's own songs cannot be taken out, an added one can.
        app.remove_from_smart_shuffle("spotify:track:own1".into());
        assert_eq!(entries(&app).len(), 10);
        let added = mixed.iter().find(|entry| entry.added).unwrap();
        app.remove_from_smart_shuffle(added.track.uri.clone());
        assert_eq!(entries(&app).len(), 9);
        assert!(
            app.smart
                .as_ref()
                .unwrap()
                .removed
                .contains(&added.track.uri)
        );
    }

    #[test]
    fn without_playback_here_the_list_is_mixed_without_additions() {
        let mut app = app("smart-shuffle-off");
        with_list(&mut app);
        app.radio_pages.clear();
        app.local_playback = LocalPlayback::Unavailable;
        app.start_smart_shuffle(Page::Playlist("p".into()), false);
        app.actions.clear();
        app.tick_smart_shuffle(&egui::Context::default());
        assert_eq!(entries(&app).len(), 8);
        assert!(app.smart.as_ref().unwrap().without_additions);
        assert!(app.actions.is_empty(), "nothing was asked to play");
    }
}
