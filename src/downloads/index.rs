//! What the listener asked to keep, and where each file of it stands.
//!
//! A pure model: no disk, no network. A *group* is one thing the listener
//! downloaded (a song, an episode, an album, a playlist, a show or Liked
//! Songs); an *item* is one file a group needs. An item lives as long as a
//! group holds it.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// The uri of the Liked Songs group, which Spotify has no uri of its own for.
pub const LIKED: &str = "spotify:collection:liked";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Song,
    Episode,
    Album,
    Playlist,
    Liked,
    Show,
}

impl Kind {
    /// The kind a uri is downloaded as, if it can be downloaded at all.
    pub fn of(uri: &str) -> Option<Self> {
        if uri == LIKED {
            return Some(Self::Liked);
        }
        match uri.strip_prefix("spotify:")?.split(':').next()? {
            "track" => Some(Self::Song),
            "episode" => Some(Self::Episode),
            "album" => Some(Self::Album),
            "playlist" => Some(Self::Playlist),
            "show" => Some(Self::Show),
            // The older form, `spotify:user:<id>:playlist:<id>`.
            "user" => uri.contains(":playlist:").then_some(Self::Playlist),
            _ => None,
        }
    }

    /// One song or episode, which holds only itself.
    pub fn is_single(self) -> bool {
        matches!(self, Self::Song | Self::Episode)
    }
}

/// Why an item is not downloading.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// Spotify does not offer this one to this account.
    Unavailable,
    /// The disk has no room for it.
    NoSpace,
    /// The listener's limit for downloads would be passed.
    Limit,
    /// Anything else, as the system or Spotify worded it.
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Waiting,
    Done,
    Problem(Problem),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub title: String,
    /// The artists of a song, or the show of an episode.
    pub subtitle: String,
    pub image: Option<String>,
    pub duration_ms: u32,
    /// The audio file's id in hex, once Spotify has named it.
    pub file: Option<String>,
    /// The file's size in bytes, once known.
    pub size: u64,
    /// The quality the file was chosen for, in kbit/s.
    pub quality: u16,
    /// A file of another quality is being fetched to replace this finished
    /// one.
    pub updating: bool,
    /// That file's id, once Spotify has named it.
    pub next: Option<String>,
    /// Why the last replacement did not arrive.
    pub update_problem: Option<Problem>,
    pub state: State,
    pub paused: bool,
    /// Bytes on disk of a file still downloading. Read from the disk at
    /// start, so it is not saved.
    #[serde(skip)]
    pub received: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub uri: String,
    pub kind: Kind,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub image: Option<String>,
    /// The songs or episodes it holds, in order. Empty until resolved.
    #[serde(default)]
    pub members: Vec<String>,
    /// Whether `members` has been read at least once.
    #[serde(default)]
    pub resolved: bool,
    #[serde(default)]
    pub paused: bool,
    /// Why its list of songs could not be read.
    #[serde(default)]
    pub problem: Option<Problem>,
}

/// Where a whole group, or one song, stands, as shown beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Its list of songs is not known yet.
    Preparing,
    Waiting {
        done: usize,
        total: usize,
        received: u64,
        size: u64,
    },
    Paused {
        done: usize,
        total: usize,
    },
    Done {
        total: usize,
        size: u64,
    },
    Problem {
        problem: Problem,
        done: usize,
        total: usize,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// Newest last.
    pub groups: Vec<Group>,
    pub items: BTreeMap<String, Item>,
    /// The whole queue is held.
    pub paused: bool,
}

impl Library {
    pub fn group(&self, uri: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.uri == uri)
    }

    fn group_mut(&mut self, uri: &str) -> Option<&mut Group> {
        self.groups.iter_mut().find(|group| group.uri == uri)
    }

    /// Downloads `uri`. Asking again for what is already held resumes it and
    /// retries what failed.
    pub fn add(&mut self, uri: &str, name: &str, image: Option<String>) -> bool {
        let Some(kind) = Kind::of(uri) else {
            return false;
        };
        if self.group(uri).is_some() {
            self.resume(uri);
            self.retry(uri);
            return true;
        }
        let single = kind.is_single();
        self.groups.push(Group {
            uri: uri.to_owned(),
            kind,
            name: name.to_owned(),
            image,
            members: if single {
                vec![uri.to_owned()]
            } else {
                Vec::new()
            },
            resolved: single,
            paused: false,
            problem: None,
        });
        if single {
            let item = self.items.entry(uri.to_owned()).or_default();
            if item.title.is_empty() {
                item.title = name.to_owned();
            }
            item.paused = false;
        }
        true
    }

    /// Stops keeping `uri`. Songs another group holds stay. Returns the items
    /// nothing holds any more.
    pub fn remove(&mut self, uri: &str) -> Vec<(String, Item)> {
        self.groups.retain(|group| group.uri != uri);
        self.drop_orphans()
    }

    pub fn clear(&mut self) -> Vec<(String, Item)> {
        self.groups.clear();
        self.paused = false;
        self.drop_orphans()
    }

    /// Takes the songs a collection holds now: new ones are queued, ones that
    /// left go unless something else holds them.
    pub fn set_members(&mut self, uri: &str, members: Vec<String>) -> Vec<(String, Item)> {
        let Some(group) = self.group_mut(uri) else {
            return Vec::new();
        };
        if group.kind.is_single() {
            return Vec::new();
        }
        let mut seen = BTreeSet::new();
        let members: Vec<String> = members
            .into_iter()
            .filter(|uri| Kind::of(uri).is_some_and(Kind::is_single))
            .filter(|uri| seen.insert(uri.clone()))
            .collect();
        group.members = members.clone();
        group.resolved = true;
        group.problem = None;
        for member in members {
            self.items.entry(member).or_default();
        }
        self.drop_orphans()
    }

    fn drop_orphans(&mut self) -> Vec<(String, Item)> {
        let held: BTreeSet<&String> = self
            .groups
            .iter()
            .flat_map(|group| &group.members)
            .collect();
        let orphans: Vec<String> = self
            .items
            .keys()
            .filter(|uri| !held.contains(uri))
            .cloned()
            .collect();
        orphans
            .into_iter()
            .filter_map(|uri| self.items.remove_entry(&uri))
            .collect()
    }

    pub fn pause(&mut self, uri: &str) {
        if let Some(group) = self.group_mut(uri) {
            group.paused = true;
        } else if let Some(item) = self.items.get_mut(uri) {
            item.paused = true;
        }
    }

    pub fn resume(&mut self, uri: &str) {
        self.paused = false;
        let members = match self.group_mut(uri) {
            Some(group) => {
                group.paused = false;
                group.members.clone()
            }
            None => vec![uri.to_owned()],
        };
        for member in members {
            if let Some(item) = self.items.get_mut(&member) {
                item.paused = false;
            }
        }
    }

    pub fn retry(&mut self, uri: &str) {
        let members = match self.group_mut(uri) {
            Some(group) => {
                group.problem = None;
                group.members.clone()
            }
            None => vec![uri.to_owned()],
        };
        for member in members {
            if let Some(item) = self.items.get_mut(&member)
                && matches!(item.state, State::Problem(_))
            {
                item.state = State::Waiting;
            }
        }
    }

    pub fn retry_all(&mut self) {
        let groups: Vec<String> = self.groups.iter().map(|group| group.uri.clone()).collect();
        for uri in groups {
            self.retry(&uri);
        }
    }

    /// Whether an item may be fetched now: not paused itself, and held by at
    /// least one group that is running.
    pub fn runnable(&self, uri: &str) -> bool {
        !self.paused
            && self.items.get(uri).is_some_and(|item| !item.paused)
            && self
                .groups
                .iter()
                .any(|group| !group.paused && group.members.iter().any(|member| member == uri))
    }

    /// Whether an item is finished at a quality other than `quality`.
    fn outdated(item: &Item, quality: u16) -> bool {
        item.state == State::Done && !item.updating && item.quality != quality
    }

    /// The items of a group, or one item, finished at another quality than
    /// `quality`: everything when `uri` is `None`.
    pub fn count_outdated(&self, uri: Option<&str>, quality: u16) -> usize {
        self.of(uri)
            .filter_map(|uri| self.items.get(uri))
            .filter(|item| Self::outdated(item, quality))
            .count()
    }

    fn of<'a>(&'a self, uri: Option<&'a str>) -> Box<dyn Iterator<Item = &'a str> + 'a> {
        match uri {
            None => Box::new(self.items.keys().map(String::as_str)),
            Some(uri) => match self.group(uri) {
                Some(group) => Box::new(group.members.iter().map(String::as_str)),
                None => Box::new(std::iter::once(uri)),
            },
        }
    }

    /// Queues those to be fetched again. Each keeps the file it has until the
    /// new one is whole.
    pub fn update(&mut self, uri: Option<&str>, quality: u16) {
        let wanted: Vec<String> = self.of(uri).map(str::to_owned).collect();
        for uri in wanted {
            if let Some(item) = self.items.get_mut(&uri)
                && Self::outdated(item, quality)
            {
                item.updating = true;
                item.paused = false;
                item.update_problem = None;
                item.received = 0;
            }
        }
        match uri {
            Some(uri) => {
                if let Some(group) = self.group_mut(uri) {
                    group.paused = false;
                }
            }
            None => self
                .groups
                .iter_mut()
                .for_each(|group| group.paused = false),
        }
        self.paused = false;
    }

    /// The next items to fetch, in the order they were asked for.
    pub fn next_waiting(&self, busy: &BTreeSet<String>, count: usize) -> Vec<String> {
        let mut found = Vec::new();
        if self.paused {
            return found;
        }
        for group in self.groups.iter().filter(|group| !group.paused) {
            for uri in &group.members {
                if found.len() == count {
                    return found;
                }
                let waiting = self.items.get(uri).is_some_and(|item| {
                    !item.paused
                        && (item.state == State::Waiting
                            || (item.state == State::Done && item.updating))
                });
                if waiting && !busy.contains(uri) && !found.contains(uri) {
                    found.push(uri.clone());
                }
            }
        }
        found
    }

    /// Collections whose list of songs has never been read.
    pub fn unresolved(&self) -> impl Iterator<Item = &Group> {
        self.groups
            .iter()
            .filter(|group| !group.resolved && !group.paused && group.problem.is_none())
    }

    /// Where a downloaded group or a held song stands; `None` if it was never
    /// asked for.
    pub fn status(&self, uri: &str) -> Option<Status> {
        if let Some(group) = self.group(uri) {
            if let Some(problem) = &group.problem
                && !group.resolved
            {
                return Some(Status::Problem {
                    problem: problem.clone(),
                    done: 0,
                    total: 0,
                });
            }
            if !group.resolved {
                return Some(if group.paused || self.paused {
                    Status::Paused { done: 0, total: 0 }
                } else {
                    Status::Preparing
                });
            }
            let items = group.members.iter().filter_map(|uri| self.items.get(uri));
            return Some(self.summarise(items, group.paused));
        }
        let item = self.items.get(uri)?;
        let held = self.runnable(uri) || item.state != State::Waiting;
        Some(self.summarise(std::iter::once(item), !held))
    }

    fn summarise<'a>(&self, items: impl Iterator<Item = &'a Item>, paused: bool) -> Status {
        let (mut done, mut total, mut received, mut size) = (0, 0, 0_u64, 0_u64);
        let mut problem = None;
        let mut waiting = 0;
        for item in items {
            total += 1;
            size += item.size;
            match &item.state {
                State::Done if item.updating => {
                    received += item.received;
                    if !item.paused {
                        waiting += 1;
                    }
                }
                State::Done => {
                    done += 1;
                    received += item.size;
                }
                State::Waiting => {
                    received += item.received;
                    if !item.paused {
                        waiting += 1;
                    }
                }
                State::Problem(found) => problem = Some(found.clone()),
            }
        }
        if done == total {
            return Status::Done { total, size };
        }
        if waiting > 0 && !paused && !self.paused {
            return Status::Waiting {
                done,
                total,
                received,
                size,
            };
        }
        match problem {
            Some(problem) => Status::Problem {
                problem,
                done,
                total,
            },
            None => Status::Paused { done, total },
        }
    }

    /// Where one song or episode's file stands, cheaply enough for every
    /// row on screen.
    pub fn mark(&self, uri: &str) -> Option<&State> {
        self.items.get(uri).map(|item| &item.state)
    }

    /// Whether some item still needs `file`.
    pub fn names(&self, file: &str) -> bool {
        self.items
            .values()
            .any(|item| item.file.as_deref() == Some(file) || item.next.as_deref() == Some(file))
    }

    /// Bytes of the finished files, each counted once.
    pub fn bytes(&self) -> u64 {
        let mut seen = BTreeSet::new();
        self.items
            .values()
            .filter(|item| item.state == State::Done)
            .filter(|item| item.file.as_ref().is_some_and(|file| seen.insert(file)))
            .map(|item| item.size)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn members(names: &[&str]) -> Vec<String> {
        names
            .iter()
            .map(|name| format!("spotify:track:{name}"))
            .collect()
    }

    fn finish(library: &mut Library, name: &str) {
        let item = library
            .items
            .get_mut(&format!("spotify:track:{name}"))
            .unwrap();
        item.state = State::Done;
        item.file = Some(name.into());
        item.size = 10;
    }

    #[test]
    fn a_song_two_groups_hold_stays_until_both_let_it_go() {
        let mut library = Library::default();
        assert!(library.add("spotify:track:a", "A", None));
        library.add("spotify:playlist:p", "P", None);
        library.set_members("spotify:playlist:p", members(&["a", "b"]));
        let gone = library.remove("spotify:track:a");
        assert!(gone.is_empty());
        let gone = library.remove("spotify:playlist:p");
        assert_eq!(gone.len(), 2);
        assert!(library.items.is_empty());
    }

    #[test]
    fn a_changed_playlist_queues_new_songs_and_drops_removed_ones() {
        let mut library = Library::default();
        library.add("spotify:playlist:p", "P", None);
        assert_eq!(
            library.status("spotify:playlist:p"),
            Some(Status::Preparing)
        );
        library.set_members("spotify:playlist:p", members(&["a", "b", "a"]));
        finish(&mut library, "a");
        finish(&mut library, "b");
        let gone = library.set_members("spotify:playlist:p", members(&["b", "c"]));
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].0, "spotify:track:a");
        assert_eq!(
            library.next_waiting(&BTreeSet::new(), 5),
            members(&["c"]),
            "only the new song is fetched"
        );
    }

    #[test]
    fn pausing_a_group_leaves_songs_another_group_still_wants() {
        let mut library = Library::default();
        library.add("spotify:album:x", "X", None);
        library.set_members("spotify:album:x", members(&["a", "b"]));
        library.add("spotify:track:b", "B", None);
        library.pause("spotify:album:x");
        assert_eq!(library.next_waiting(&BTreeSet::new(), 5), members(&["b"]));
        assert!(matches!(
            library.status("spotify:album:x"),
            Some(Status::Paused { done: 0, total: 2 })
        ));
        library.resume("spotify:album:x");
        assert_eq!(library.next_waiting(&BTreeSet::new(), 5).len(), 2);
    }

    #[test]
    fn a_failure_is_reported_and_retry_queues_it_again() {
        let mut library = Library::default();
        library.add("spotify:track:a", "A", None);
        library.items.get_mut("spotify:track:a").unwrap().state = State::Problem(Problem::NoSpace);
        assert!(library.next_waiting(&BTreeSet::new(), 5).is_empty());
        assert!(matches!(
            library.status("spotify:track:a"),
            Some(Status::Problem {
                problem: Problem::NoSpace,
                ..
            })
        ));
        library.add("spotify:track:a", "A", None);
        assert_eq!(library.next_waiting(&BTreeSet::new(), 5).len(), 1);
    }

    #[test]
    fn only_songs_episodes_and_their_collections_download() {
        assert_eq!(Kind::of("spotify:user:me:playlist:p"), Some(Kind::Playlist));
        assert_eq!(Kind::of("spotify:local:a:b:c:1"), None);
        assert_eq!(Kind::of("spotify:artist:a"), None);
        let mut library = Library::default();
        assert!(!library.add("spotify:artist:a", "A", None));
        library.add("spotify:playlist:p", "P", None);
        library.set_members(
            "spotify:playlist:p",
            vec!["spotify:local:a:b:c:1".into(), "spotify:episode:e".into()],
        );
        assert_eq!(library.items.len(), 1);
    }
}
