//! HTTP routes.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use envpaste_protocol::{CreateRequest, ErrorBody, FillSubmit, RequestState};
use serde::Deserialize;

use crate::config::Config;
use crate::store::{Error, Store};
use crate::{token, web};

/// Largest request body. The ciphertext limit is 64 KiB; base64 and JSON add about a third.
pub const BODY_LIMIT: usize = 96 * 1024;
/// Longest `?wait=` an agent may ask for, in seconds.
pub const MAX_WAIT_SECS: u64 = 120;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
img-src 'self' data:; form-action 'none'; frame-ancestors 'none'; base-uri 'none'";

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<Store>,
    pub cfg: Arc<Config>,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/api/requests", post(create))
        .route("/api/requests/{id}", get(status).delete(cancel))
        .route("/api/requests/{id}/payload", get(payload))
        .route("/api/fill/{token}", get(fill_info).post(fill_submit))
        .route("/healthz", get(|| async { "ok" }))
        .route("/", get(page))
        .route("/f/{token}", get(page))
        .route("/assets/{name}", get(asset))
        .fallback(|| async { Error::NotFound })
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, msg) = match self {
            Error::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            Error::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized".into()),
            Error::NotFound => (StatusCode::NOT_FOUND, "not found, expired or already used up".into()),
            Error::Gone => (StatusCode::GONE, "this link was already used".into()),
            Error::NotFilled => (StatusCode::CONFLICT, "not filled yet".into()),
            Error::TooManyOpen => (StatusCode::TOO_MANY_REQUESTS, "too many open requests, try later".into()),
        };
        (status, Json(ErrorBody { error: msg })).into_response()
    }
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    res
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ").map(str::trim)
}

/// Label of the agent token in the request, checked against every configured token.
fn agent_label(cfg: &Config, headers: &HeaderMap) -> Result<String, Error> {
    let h = token::hash(bearer(headers).ok_or(Error::Unauthorized)?);
    let mut found = None;
    for t in &cfg.agent_tokens {
        if token::eq(&h, &t.hash) {
            found = Some(t.label.clone());
        }
    }
    found.ok_or(Error::Unauthorized)
}

fn json<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(body).map_err(|e| Error::BadRequest(format!("invalid JSON: {e}")))
}

async fn create(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Result<impl IntoResponse, Error> {
    let label = agent_label(&st.cfg, &headers)?;
    let req: CreateRequest = json(&body)?;
    let resp = st.store.create(req, &label, &st.cfg.public_url)?;
    Ok((StatusCode::CREATED, Json(resp)))
}

#[derive(Deserialize)]
struct WaitQuery {
    wait: Option<u64>,
}

async fn status(
    State(st): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<WaitQuery>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    let pickup = bearer(&headers).ok_or(Error::Unauthorized)?;
    let (status, mut rx) = st.store.status(&id, pickup)?;
    let wait = q.wait.unwrap_or(0).min(MAX_WAIT_SECS);
    if status.state == RequestState::Pending && wait > 0 {
        // Ends early when the request is filled, or removed (the sender is dropped).
        let _ = tokio::time::timeout(Duration::from_secs(wait), rx.wait_for(|s| *s != RequestState::Pending)).await;
        return Ok(Json(st.store.status(&id, pickup)?.0));
    }
    Ok(Json(status))
}

async fn payload(
    State(st): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    let pickup = bearer(&headers).ok_or(Error::Unauthorized)?;
    Ok(Json(st.store.payload(&id, pickup)?))
}

async fn cancel(
    State(st): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    let pickup = bearer(&headers).ok_or(Error::Unauthorized)?;
    st.store.cancel(&id, pickup)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn fill_info(State(st): State<AppState>, Path(token): Path<String>) -> Result<impl IntoResponse, Error> {
    Ok(Json(st.store.fill_info(&token)?))
}

async fn fill_submit(
    State(st): State<AppState>,
    Path(token): Path<String>,
    body: Bytes,
) -> Result<impl IntoResponse, Error> {
    let submit: FillSubmit = json(&body)?;
    st.store.fill_submit(&token, submit)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The fill page. It reads the fill token from its own URL.
async fn page() -> Html<&'static str> {
    Html(web::INDEX)
}

async fn asset(Path(name): Path<String>) -> Result<impl IntoResponse, Error> {
    let (content_type, body) = web::asset(&name).ok_or(Error::NotFound)?;
    Ok(([(header::CONTENT_TYPE, content_type)], body))
}
