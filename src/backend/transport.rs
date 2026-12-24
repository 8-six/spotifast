//! Controlling another device over Spotify Connect.

use super::*;

/// The device a player command names, for those [`over_connect`] can send:
/// `Some(None)` for one meant for whichever device plays.
pub(super) fn command_device(request: &ApiRequest) -> Option<Option<&str>> {
    match request {
        ApiRequest::Remote { device_id, .. }
        | ApiRequest::ShufflePlay { device_id, .. }
        | ApiRequest::AddToQueue { device_id, .. }
        | ApiRequest::AddManyToQueue { device_id, .. } => Some(device_id.as_deref()),
        ApiRequest::Transfer { device_id, .. } => Some(Some(device_id)),
        _ => None,
    }
}

/// Whether the Web API refused a player command because its device is
/// restricted ("Restricted device"). "Restriction violated" says nothing
/// about the device: Spotify also gives it for pausing while paused.
pub(super) fn refused_as_restricted(response: &ApiResponse) -> bool {
    // A batch the Web API already queued part of is not sent again.
    if matches!(response, ApiResponse::QueueBatchAdded { added, .. } if *added > 0) {
        return false;
    }
    let (ApiResponse::Remote { result, .. }
    | ApiResponse::Transferred { result, .. }
    | ApiResponse::QueueAdded { result, .. }
    | ApiResponse::QueueBatchAdded { result, .. }) = response
    else {
        return false;
    };
    matches!(
        result,
        Err(ApiError::Status { status: 403, message })
            if message.to_ascii_lowercase().contains("restricted device")
    )
}

/// Player commands for a device the Web API refuses (a Sonos, say) go over
/// the session's Connect state service instead. `None` leaves the request
/// to the Web API. See [`crate::sonos`].
pub(super) async fn over_connect(
    engine: &Engine,
    connect: &crate::sonos::Controller,
    request: &ApiRequest,
) -> Option<ApiResponse> {
    let session = engine.session();
    let playing = engine.active_device();
    Some(match request {
        ApiRequest::Remote {
            action,
            device_id,
            play,
            position_ms,
            percent,
            flag,
            repeat,
        } => {
            let to = connect.command_target(device_id.as_deref(), playing.as_deref())?;
            let result = match crate::sonos::command_body(
                *action,
                play.as_ref(),
                *position_ms,
                *flag,
                repeat,
            ) {
                Some(body) => crate::sonos::command(session, &to, &body).await,
                None => crate::sonos::set_volume(session, &to, *percent).await,
            };
            ApiResponse::Remote {
                action: *action,
                result,
            }
        }
        ApiRequest::ShufflePlay { device_id, play } => {
            let to = connect.command_target(device_id.as_deref(), playing.as_deref())?;
            let shuffle = crate::sonos::command_body(RemoteAction::Shuffle, None, 0, true, "")?;
            let start = crate::sonos::command_body(RemoteAction::Play, Some(play), 0, false, "")?;
            let result = shuffle_then_play(shuffle, start, |body| {
                let to = &to;
                async move { crate::sonos::command(session, to, &body).await }
            })
            .await;
            ApiResponse::Remote {
                action: RemoteAction::Play,
                result,
            }
        }
        ApiRequest::Transfer { device_id, .. } => {
            connect.restricted_target(Some(device_id))?;
            ApiResponse::Transferred {
                result: connect.transfer(session, device_id).await,
                device_id: device_id.clone(),
            }
        }
        ApiRequest::AddToQueue {
            uri,
            device_id,
            label,
        } => {
            let to = connect.command_target(device_id.as_deref(), playing.as_deref())?;
            let (_, result) = connect
                .add_to_queue(session, &to, std::slice::from_ref(uri))
                .await;
            ApiResponse::QueueAdded {
                result,
                label: label.clone(),
            }
        }
        ApiRequest::AddManyToQueue {
            request,
            uris,
            device_id,
        } => {
            let to = connect.command_target(device_id.as_deref(), playing.as_deref())?;
            let (added, result) = connect.add_to_queue(session, &to, uris).await;
            ApiResponse::QueueBatchAdded {
                request: *request,
                added,
                result,
            }
        }
        _ => return None,
    })
}

/// Waits for shuffle to succeed before starting playback, preserving either error.
pub(super) async fn shuffle_then_play<F, Fut>(
    shuffle: serde_json::Value,
    play: serde_json::Value,
    mut send: F,
) -> ApiResult<()>
where
    F: FnMut(serde_json::Value) -> Fut,
    Fut: std::future::Future<Output = ApiResult<()>>,
{
    send(shuffle).await?;
    send(play).await
}

/// Whether a request is a bulk playlist page while bulk reads are paused
/// after a session timeout, so it skips every session route.
pub(super) fn stalled_bulk_page(request: &ApiRequest, paused: bool) -> bool {
    paused && matches!(request, ApiRequest::PlaylistItems { bulk: true, .. })
}

/// Whether a session signed in as `username` answers for the Web API's
/// account. Local playback is approved separately, and another account's
/// view of a playlist is not this one's.
pub(super) fn same_account(username: &str, account: Option<&AccountId>) -> bool {
    account.is_some_and(|account| account.as_str() == username)
}
