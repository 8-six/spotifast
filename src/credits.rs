//! Who made a song.
//!
//! The groups (performers, writers, producers) come from the read-only
//! request Spotify's own apps make over the signed-in session. It is private,
//! so when it does not answer, the roles in the track's own metadata stand in.
//! Nothing is written, and nothing is asked until a view shows credits.

use librespot_core::{Session, SpotifyId, SpotifyUri};
use librespot_metadata::Metadata as _;
use librespot_metadata::artist::ArtistRole;
use serde::Deserialize;

/// One person or act, with what they did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreditPerson {
    pub name: String,
    pub uri: Option<String>,
    pub roles: Vec<String>,
}

/// A heading as Spotify words it, and who it lists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreditGroup {
    pub title: String,
    pub people: Vec<CreditPerson>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackCredits {
    pub groups: Vec<CreditGroup>,
    pub sources: Vec<String>,
}

impl TrackCredits {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Answer {
    role_credits: Vec<Role>,
    source_names: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Role {
    role_title: String,
    artists: Vec<Person>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Person {
    name: String,
    uri: Option<String>,
    subroles: Vec<String>,
}

/// Reads the request's answer. Empty groups and nameless people are dropped.
fn parse(body: &[u8]) -> Result<TrackCredits, serde_json::Error> {
    let answer: Answer = serde_json::from_slice(body)?;
    let groups = answer
        .role_credits
        .into_iter()
        .map(|role| CreditGroup {
            title: role.role_title,
            people: role
                .artists
                .into_iter()
                .filter(|person| !person.name.trim().is_empty())
                .map(|person| CreditPerson {
                    name: person.name,
                    uri: person.uri.filter(|uri| !uri.is_empty()),
                    roles: person.subroles,
                })
                .collect(),
        })
        .filter(|group: &CreditGroup| !group.title.is_empty() && !group.people.is_empty())
        .collect();
    Ok(TrackCredits {
        groups,
        sources: answer
            .source_names
            .into_iter()
            .filter(|name| !name.is_empty())
            .collect(),
    })
}

/// The metadata's roles, as one group of performers and one of composers.
/// Titles are Spotify's English ones, as the request's are.
fn from_roles(artists: impl IntoIterator<Item = (String, String, ArtistRole)>) -> TrackCredits {
    let mut performers: Vec<CreditPerson> = Vec::new();
    let mut writers: Vec<CreditPerson> = Vec::new();
    for (name, uri, role) in artists {
        let (list, label) = match role {
            ArtistRole::ARTIST_ROLE_MAIN_ARTIST => (&mut performers, "Main artist"),
            ArtistRole::ARTIST_ROLE_FEATURED_ARTIST => (&mut performers, "Featured artist"),
            ArtistRole::ARTIST_ROLE_REMIXER => (&mut performers, "Remixer"),
            ArtistRole::ARTIST_ROLE_CONDUCTOR => (&mut performers, "Conductor"),
            ArtistRole::ARTIST_ROLE_ORCHESTRA => (&mut performers, "Orchestra"),
            ArtistRole::ARTIST_ROLE_ACTOR => (&mut performers, "Actor"),
            ArtistRole::ARTIST_ROLE_COMPOSER => (&mut writers, "Composer"),
            ArtistRole::ARTIST_ROLE_UNKNOWN => continue,
        };
        match list.iter_mut().find(|person| person.name == name) {
            Some(person) => person.roles.push(label.into()),
            None => list.push(CreditPerson {
                name,
                uri: Some(uri),
                roles: vec![label.into()],
            }),
        }
    }
    TrackCredits {
        groups: [("Performers", performers), ("Writers", writers)]
            .into_iter()
            .filter(|(_, people)| !people.is_empty())
            .map(|(title, people)| CreditGroup {
                title: title.into(),
                people,
            })
            .collect(),
        sources: Vec::new(),
    }
}

/// The credits of the song at `uri` (`spotify:track:…`).
pub async fn read(session: &Session, uri: &str) -> anyhow::Result<TrackCredits> {
    let id = uri
        .strip_prefix("spotify:track:")
        .and_then(|id| SpotifyId::from_base62(id).ok())
        .ok_or_else(|| anyhow::anyhow!("not a song"))?;
    let endpoint = format!(
        "/track-credits-view/v0/experimental/{}/credits",
        id.to_base62()
    );
    let asked = session
        .spclient()
        .request_as_json(&http::Method::GET, &endpoint, None, None)
        .await;
    match asked
        .map_err(anyhow::Error::from)
        .and_then(|body| Ok(parse(&body)?))
    {
        Ok(credits) if !credits.is_empty() => return Ok(credits),
        Ok(_) => {}
        Err(error) => log::debug!("credits request failed: {error:#}"),
    }
    let track = librespot_metadata::Track::get(session, &SpotifyUri::Track { id }).await?;
    Ok(from_roles(track.artists_with_role.iter().map(|artist| {
        (artist.name.clone(), artist.id.to_uri(), artist.role)
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_keep_spotifys_titles_and_order_and_drop_empty_ones() {
        let body = br#"{"trackUri":"spotify:track:x","trackTitle":"Song",
          "roleCredits":[
            {"roleTitle":"Performers","artists":[
              {"uri":"spotify:artist:a","name":"Ana","subroles":["main artist"],"weight":1.0},
              {"name":"  "}]},
            {"roleTitle":"Writers","artists":[{"uri":"","name":"Bo"}]},
            {"roleTitle":"Producers","artists":[]}],
          "extendedCredits":[],"sourceNames":["Label",""]}"#;
        let credits = parse(body).unwrap();
        let titles: Vec<&str> = credits.groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Performers", "Writers"]);
        assert_eq!(credits.groups[0].people.len(), 1);
        assert_eq!(credits.groups[0].people[0].roles, ["main artist"]);
        assert_eq!(credits.groups[1].people[0].uri, None);
        assert_eq!(credits.sources, ["Label"]);
        assert!(parse(br#"{}"#).unwrap().is_empty());
        assert!(parse(b"<html>").is_err());
    }

    #[test]
    fn metadata_roles_group_one_person_once() {
        let person = |name: &str, role| (name.to_string(), format!("spotify:artist:{name}"), role);
        let credits = from_roles([
            person("Ana", ArtistRole::ARTIST_ROLE_MAIN_ARTIST),
            person("Ana", ArtistRole::ARTIST_ROLE_REMIXER),
            person("Ana", ArtistRole::ARTIST_ROLE_COMPOSER),
            person("Who", ArtistRole::ARTIST_ROLE_UNKNOWN),
        ]);
        assert_eq!(credits.groups.len(), 2);
        assert_eq!(
            credits.groups[0].people[0].roles,
            ["Main artist", "Remixer"]
        );
        assert_eq!(credits.groups[1].title, "Writers");
    }
}
