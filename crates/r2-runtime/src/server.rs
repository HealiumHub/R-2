use crate::coordinator::Coordinator;
use axum::{
    extract::{Path as AxumPath, Query, State},
    http::{HeaderMap, StatusCode},
    response::sse::{Event as SseEvent, KeepAlive, Sse},
    routing::{get, post},
    Json, Router,
};
use futures::stream::{self, Stream};
use r2_core::*;
use r2_policy::RightsBoundary;
use r2_protocol::*;
use r2_store::{AuthTokenRecord, StageArtifactRequest};
use serde::Deserialize;
use std::convert::Infallible;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

#[derive(Deserialize)]
pub struct EventsQuery {
    #[serde(default)]
    pub after: u64,
}

#[derive(Deserialize)]
pub struct StageArtifactHttpBody {
    pub project_id: ProjectId,
    pub media_type: String,
    pub expected_sha256: Option<Sha256Hash>,
    pub rights: RightsDecision,
    pub content_utf8: String,
}

/// Builds the Team Coordinator Axum HTTP + SSE router (§3.3 Profile B, §18.3, DEC-006).
/// Every mutating & project-scoped endpoint requires a verified bearer token mapped
/// server-side to an active member or worker identity (never trusts client-supplied actor!).
pub fn build_team_router(coordinator: Coordinator) -> Router {
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/projects/{id}/snapshot", get(get_snapshot))
        .route("/v1/projects/{id}/commands", post(submit_command))
        .route("/v1/projects/{id}/events", get(stream_events))
        .route("/v1/artifacts/stage", post(stage_artifact))
        .route("/v1/artifacts/{id}", get(read_artifact))
        .with_state(coordinator)
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "ok",
        "protocol_version": PROTOCOL_VERSION
    }))
}

fn authenticate(
    coord: &Coordinator,
    headers: &HeaderMap,
) -> Result<AuthTokenRecord, (StatusCode, Json<serde_json::Value>)> {
    let raw = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error_code": "permission_denied",
                    "message": "missing Authorization: Bearer <token>"
                })),
            )
        })?;

    coord
        .store
        .verify_bearer_token(raw, coord.clock.now_utc())
        .map_err(|e| {
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error_code": e.code(),
                    "message": e.to_string()
                })),
            )
        })
}

async fn get_snapshot(
    State(coord): State<Coordinator>,
    headers: HeaderMap,
    AxumPath(project_id): AxumPath<String>,
) -> Result<Json<ProjectSnapshot>, (StatusCode, Json<serde_json::Value>)> {
    let auth = authenticate(&coord, &headers)?;
    let pid = ProjectId::from_raw(project_id);
    if auth.project_id != pid {
        return Err((
            StatusCode::FORBIDDEN,
            Json(
                serde_json::json!({"error_code": "permission_denied", "message": "token not scoped to project"}),
            ),
        ));
    }
    coord.get_snapshot(&pid).map(Json).map_err(|e| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error_code": e.code(), "message": e.to_string()})),
        )
    })
}

async fn submit_command(
    State(coord): State<Coordinator>,
    headers: HeaderMap,
    AxumPath(project_id): AxumPath<String>,
    Json(mut envelope): Json<CommandEnvelope>,
) -> Result<(StatusCode, Json<CommandResponse>), (StatusCode, Json<serde_json::Value>)> {
    let auth = authenticate(&coord, &headers)?;
    let pid = ProjectId::from_raw(project_id);
    if auth.project_id != pid {
        return Err((
            StatusCode::FORBIDDEN,
            Json(
                serde_json::json!({"error_code": "permission_denied", "message": "cross-project token rejected"}),
            ),
        ));
    }
    envelope.project_id = pid;
    let verified_actor = Actor {
        kind: auth.actor_kind,
        id: auth.actor_id,
    };
    let resp = coord.handle_command(&verified_actor, envelope);
    let status = if resp.ok {
        StatusCode::OK
    } else {
        match resp.error_code {
            Some(ErrorCode::PermissionDenied) | Some(ErrorCode::RightsDenied) => {
                StatusCode::FORBIDDEN
            }
            Some(ErrorCode::NotFound) => StatusCode::NOT_FOUND,
            Some(ErrorCode::StaleRevision) | Some(ErrorCode::Conflict) => StatusCode::CONFLICT,
            _ => StatusCode::BAD_REQUEST,
        }
    };
    Ok((status, Json(resp)))
}

async fn stream_events(
    State(coord): State<Coordinator>,
    headers: HeaderMap,
    AxumPath(project_id): AxumPath<String>,
    Query(q): Query<EventsQuery>,
) -> Result<
    Sse<impl Stream<Item = Result<SseEvent, Infallible>>>,
    (StatusCode, Json<serde_json::Value>),
> {
    let auth = authenticate(&coord, &headers)?;
    let pid = ProjectId::from_raw(project_id);
    if auth.project_id != pid {
        return Err((
            StatusCode::FORBIDDEN,
            Json(
                serde_json::json!({"error_code": "permission_denied", "message": "cross-project SSE denied"}),
            ),
        ));
    }

    let rx = coord.subscribe_events();
    let replay = coord
        .store
        .list_events_after(&pid, q.after, 500)
        .unwrap_or_default();
    let last_replayed = replay.last().map(|e| e.sequence).unwrap_or(q.after);

    let replay_stream = stream::iter(replay.into_iter().map(|ev| {
        let data = serde_json::to_string(&ev).unwrap_or_default();
        Ok(SseEvent::default().id(ev.sequence.to_string()).data(data))
    }));

    let live_stream = BroadcastStream::new(rx).filter_map(move |res| match res {
        Ok(ev) if ev.project_id == pid && ev.sequence > last_replayed => {
            let data = serde_json::to_string(&ev).unwrap_or_default();
            Some(Ok(SseEvent::default()
                .id(ev.sequence.to_string())
                .data(data)))
        }
        _ => None,
    });

    Ok(Sse::new(replay_stream.chain(live_stream)).keep_alive(KeepAlive::default()))
}

async fn stage_artifact(
    State(coord): State<Coordinator>,
    headers: HeaderMap,
    Json(body): Json<StageArtifactHttpBody>,
) -> Result<Json<ArtifactManifest>, (StatusCode, Json<serde_json::Value>)> {
    let auth = authenticate(&coord, &headers)?;
    if auth.project_id != body.project_id {
        return Err((
            StatusCode::FORBIDDEN,
            Json(
                serde_json::json!({"error_code": "permission_denied", "message": "project mismatch"}),
            ),
        ));
    }
    let manifest = coord
        .cas
        .stage_and_commit(
            StageArtifactRequest {
                project_id: body.project_id,
                owner_member_id: MemberId::from_raw(auth.actor_id),
                producer_attempt_id: None,
                media_type: body.media_type,
                expected_sha256: body.expected_sha256,
                input_lineage: vec![],
                rights: body.rights,
                bytes: body.content_utf8.into_bytes(),
                now: coord.clock.now_utc(),
            },
            &coord.scanner,
        )
        .map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error_code": e.code(), "message": e.to_string()})),
            )
        })?;
    Ok(Json(manifest))
}

async fn read_artifact(
    State(coord): State<Coordinator>,
    headers: HeaderMap,
    AxumPath(artifact_id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let auth = authenticate(&coord, &headers)?;
    let (manifest, bytes) = coord
        .cas
        .read_authorized(
            &ArtifactId::from_raw(artifact_id),
            &MemberId::from_raw(auth.actor_id),
            RightsBoundary::LocalRead,
        )
        .map_err(|e| {
            (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({"error_code": e.code(), "message": e.to_string()})),
            )
        })?;
    Ok(Json(serde_json::json!({
        "manifest": manifest,
        "content_utf8": String::from_utf8_lossy(&bytes)
    })))
}
