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

/// Whether the whole list is in hand.
enum Rows {
    Loading,
    Complete,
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

    /// Where the list being mixed stands, asking for more of it until it
    /// has all. Asked every frame, so nothing is copied.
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
                    return Rows::Complete;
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
                    return Rows::Complete;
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

    /// The songs of a complete list, without what it hides.
    fn smart_songs(&self, source: &Page) -> Vec<Track> {
        let songs: Vec<&Track> = match source {
            Page::Playlist(id) => {
                let playlist = format!("spotify:playlist:{id}");
                self.playlist_pages
                    .get(id)
                    .into_iter()
                    .flat_map(|page| &page.items.items)
                    .filter_map(|item| match item.playable() {
                        Some(PlayableItem::Track(track)) => Some(track),
                        _ => None,
                    })
                    .filter(|track| !self.hidden_in(&playlist, &track.uri))
                    .collect()
            }
            _ => self
                .library
                .liked
                .loaded()
                .map(|saved| &saved.track)
                .collect(),
        };
        songs
            .into_iter()
            .filter(|track| {
                track.is_playable != Some(false)
                    && (!track.uri.starts_with(LOCAL_URI_PREFIX)
                        || self.local_file(&track.uri).is_some())
            })
            .cloned()
            .collect()
    }

    /// The song a list without a station of its own takes one from.
    fn smart_seed_song(&self) -> Option<String> {
        let count = self.library.liked.items.len();
        if count == 0 {
            return None;
        }
        let from = rand::random_range(0..count);
        (0..count)
            .filter_map(|at| self.library.liked.items.get((from + at) % count))
            .map(|saved| &saved.track.uri)
            .find(|uri| util::uri_kind(uri) == Some("track"))
            .cloned()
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
        match self.smart_rows(&source) {
            Rows::Complete => {}
            Rows::Loading if asked_at.elapsed() < LIST_WAIT => return,
            Rows::Loading => {
                let message = gettext(self.locale, "Spotify did not send the whole list in time.");
                return self.fail_smart_shuffle(message.into_owned());
            }
            Rows::Failed(error) => return self.fail_smart_shuffle(error),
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
                    _ => self.smart_seed_song(),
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
        match seed
            .as_deref()
            .and_then(|seed| self.radio_pages.get(seed))
            .map(|page| &page.songs)
        {
            Some(Loadable::Loaded(_) | Loadable::Failed(_)) | None => {}
            Some(_) if asked_at.elapsed() < STATION_WAIT => return,
            Some(_) => {}
        }

        let songs = self.smart_songs(&source);
        if songs.is_empty() {
            let message = gettext(self.locale, "This list has no songs to play.");
            return self.fail_smart_shuffle(message.into_owned());
        }
        let station = seed
            .as_deref()
            .and_then(|seed| self.radio_pages.get(seed))
            .and_then(|page| page.songs.get().cloned())
            .unwrap_or_default();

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
            mix.state = State::Ready(Arc::new(entries));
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
        for entry in entries.iter() {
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

    /// Whether a mixed-in song can still be taken out of what plays. Another
    /// device, Soloist included, cannot have a song removed from its queue,
    /// so while the mix plays there nothing is offered.
    pub fn smart_can_remove(&self) -> bool {
        let Some(Mix {
            state: State::Ready(entries),
            ..
        }) = &self.smart
        else {
            return false;
        };
        !self
            .now_playing()
            .is_some_and(|now| !now.local && entries.iter().any(|entry| entry.track.uri == now.uri))
    }

    /// Takes a mixed-in song out of the mix, and out of this computer's
    /// queue when it is there.
    pub(super) fn remove_from_smart_shuffle(&mut self, uri: String) {
        if !self.smart_can_remove() {
            return;
        }
        self.load_generation = self.load_generation.wrapping_add(1);
        let Some(mix) = &mut self.smart else {
            return;
        };
        let State::Ready(entries) = &mut mix.state else {
            return;
        };
        let before = entries.len();
        Arc::make_mut(entries).retain(|entry: &Entry| !(entry.added && entry.track.uri == uri));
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

    fn entries(app: &App) -> Arc<Vec<Entry>> {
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

    #[test]
    fn nothing_is_removed_while_the_mix_plays_on_another_device() {
        let mut app = app("smart-shuffle-remote");
        with_list(&mut app);
        app.start_smart_shuffle(Page::Playlist("p".into()), false);
        app.tick_smart_shuffle(&egui::Context::default());
        let mixed = entries(&app);
        let added = mixed
            .iter()
            .find(|entry| entry.added)
            .unwrap()
            .track
            .uri
            .clone();
        assert!(app.smart_can_remove());

        app.remote = Some(crate::app::RemoteSnapshot {
            state: crate::api::models::PlaybackState {
                is_playing: true,
                item: Some(PlayableItem::Track(mixed[0].track.clone())),
                device: Some(crate::api::models::Device {
                    id: Some("phone".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            received_at: Instant::now(),
        });
        assert!(!app.smart_can_remove());
        app.remove_from_smart_shuffle(added);
        assert_eq!(entries(&app).len(), mixed.len());
    }
}
