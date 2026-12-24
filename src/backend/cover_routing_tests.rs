use super::*;
use crate::api::gateway::{AccountId, PlaylistAccess};

#[test]
fn cover_upload_uses_the_existing_playlist_mutation_route() {
    let api = ApiGateway::new(
        crate::http::plain_client(),
        std::sync::Arc::new(NetActivity::default()),
    );
    api.install(ApiSource::Shared, AccountId::new("me"))
        .unwrap();
    let request = ApiRequest::UploadPlaylistCover {
        id: "test".into(),
        request: 1,
        previous_urls: vec![],
        cover: crate::playlist_cover::Cover {
            jpeg: Vec::new().into(),
            encoded: "".into(),
            uri: String::new(),
        },
    };
    assert_eq!(
        operation_for(&api, &request),
        Operation::PlaylistMutation(PlaylistAccess::Unknown)
    );
    let mut playlist = Playlist {
        id: "test".into(),
        ..Default::default()
    };
    playlist.owner.id = Some("me".into());
    api.observe_playlist(&playlist);
    assert_eq!(
        operation_for(&api, &request),
        Operation::PlaylistMutation(PlaylistAccess::Owned)
    );
    playlist.owner.id = Some("other".into());
    playlist.collaborative = true;
    api.observe_playlist(&playlist);
    assert_eq!(
        operation_for(&api, &request),
        Operation::PlaylistMutation(PlaylistAccess::Collaborative)
    );
}
