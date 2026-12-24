//! The account's whole Home, as Spotify's own apps show it: every section of
//! music, in Spotify's order and with its localized title.
//!
//! It is the web player's private `home` query, read over the playback
//! session. Spotify may change it or its hash without notice, and the shelves
//! Spotifast builds from other reads stay when it does.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::models::{Album, Artist, ArtistRef, Image, Playlist};

/// The hash of the web player's `home` query, read from its bundle.
const HASH: &str = "b15801631eddd11480e2ffff75f2e7e68678c3f2fa4e9893829ee6b7dff1ff0b";
/// How many cards each section is asked for.
const CARDS: usize = 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum HomeItem {
    Playlist(Playlist),
    Album(Album),
    Artist(Artist),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HomeShelf {
    pub uri: String,
    /// Empty for the quick tiles at the top, which Spotify leaves untitled.
    pub title: String,
    pub items: Vec<HomeItem>,
}

pub(crate) fn query(timezone: &str, context_token: &str) -> Value {
    json!({
        "operationName": "home",
        "variables": {
            "homeEndUserIntegration": "INTEGRATION_WEB_PLAYER",
            "timeZone": timezone,
            "sp_t": context_token,
            "facet": "",
            "sectionItemsLimit": CARDS,
            "includeEpisodeContentRatingsV2": false,
            "includeHomeChapterVideoCards": false
        },
        "extensions": {"persistedQuery": {"version": 1, "sha256Hash": HASH}}
    })
}

/// The sections of music in an answer; `None` when it is not a Home answer.
/// Cards that are not a playlist, album or artist, such as episodes, videos
/// and audiobooks, are left out, and so is a section left with none.
pub(crate) fn parse(body: &Value) -> Option<Vec<HomeShelf>> {
    let sections = body
        .pointer("/data/home/sectionContainer/sections/items")?
        .as_array()?;
    let shelves: Vec<HomeShelf> = sections
        .iter()
        .filter_map(|section| {
            let title = section
                .pointer("/data/title/transformedLabel")
                .or_else(|| section.pointer("/data/title/text"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let items: Vec<HomeItem> = section
                .pointer("/sectionItems/items")?
                .as_array()?
                .iter()
                .filter_map(|item| card(item.pointer("/content/data")?))
                .collect();
            (!items.is_empty()).then(|| HomeShelf {
                uri: text(section, "/uri"),
                title: title.to_string(),
                items,
            })
        })
        .collect();
    (!shelves.is_empty()).then_some(shelves)
}

fn text(value: &Value, pointer: &str) -> String {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The pictures of every size under `sources`.
fn images(sources: Option<&Value>) -> Vec<Image> {
    sources
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|source| serde_json::from_value::<Image>(source.clone()).ok())
        .filter(|image| image.url.starts_with("https://"))
        .collect()
}

fn card(data: &Value) -> Option<HomeItem> {
    let uri = text(data, "/uri");
    let kind = data.get("__typename")?.as_str()?;
    let id = uri
        .rsplit(':')
        .next()
        .filter(|id| !id.is_empty())?
        .to_string();
    match kind {
        "Playlist" => {
            if uri == crate::made_for_you::UNSUPPORTED_DJ_URI {
                return None;
            }
            crate::made_for_you::playlist_card(data).map(HomeItem::Playlist)
        }
        "Album" if uri.starts_with("spotify:album:") => Some(HomeItem::Album(Album {
            id,
            name: data.get("name")?.as_str()?.to_string(),
            images: images(data.pointer("/coverArt/sources")),
            artists: data
                .pointer("/artists/items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|artist| {
                    let uri = text(artist, "/uri");
                    ArtistRef {
                        id: uri.strip_prefix("spotify:artist:").map(str::to_string),
                        name: text(artist, "/profile/name"),
                        uri: Some(uri),
                    }
                })
                .collect(),
            uri,
            ..Album::default()
        })),
        "Artist" if uri.starts_with("spotify:artist:") => Some(HomeItem::Artist(Artist {
            id,
            name: data.pointer("/profile/name")?.as_str()?.to_string(),
            images: images(data.pointer("/visuals/avatarImage/sources")),
            uri,
            ..Artist::default()
        })),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_sections_keep_their_order_and_titles_and_the_rest_is_left_out() {
        let body = json!({"data":{"home":{"sectionContainer":{"sections":{"items":[
            {"uri":"spotify:section:tiles","data":{"__typename":"HomeShortsSectionData"},
             "sectionItems":{"items":[{"content":{"data":{"__typename":"Artist",
                "uri":"spotify:artist:a","profile":{"name":"Ana"},
                "visuals":{"avatarImage":{"sources":[{"url":"https://i.scdn.co/a"}]}}}}}]}},
            {"uri":"spotify:section:shows","data":{"title":{"transformedLabel":"Shows"}},
             "sectionItems":{"items":[{"content":{"data":{"__typename":"Episode",
                "uri":"spotify:episode:e"}}}]}},
            {"uri":"spotify:section:mixes","data":{"title":{"text":"Para hoje à noite"}},
             "sectionItems":{"items":[
                {"content":{"data":{"__typename":"Playlist",
                    "uri":"spotify:playlist:1234567890123456789012","name":"Daily Mix 1"}}},
                {"content":{"data":{"__typename":"Album","uri":"spotify:album:b","name":"Disco",
                    "artists":{"items":[{"uri":"spotify:artist:a","profile":{"name":"Ana"}}]}}}},
                {"content":{"data":{"__typename":"NotFound","uri":"spotify:x:y"}}}]}}
        ]}}}}});
        let shelves = parse(&body).unwrap();
        let titles: Vec<&str> = shelves.iter().map(|shelf| shelf.title.as_str()).collect();
        assert_eq!(titles, ["", "Para hoje à noite"]);
        assert_eq!(shelves[1].items.len(), 2);
        let HomeItem::Album(album) = &shelves[1].items[1] else {
            panic!("{:?}", shelves[1].items);
        };
        assert_eq!(album.artists[0].id.as_deref(), Some("a"));
        assert!(parse(&json!({"errors":[{}]})).is_none());
        assert!(parse(&json!({"data":{"home":null}})).is_none());
    }

    #[test]
    fn the_query_names_the_operation_and_its_hash() {
        let query = query("America/Sao_Paulo", "token");
        assert_eq!(query["operationName"], "home");
        assert_eq!(query["extensions"]["persistedQuery"]["sha256Hash"], HASH);
    }
}
