//! HTTP calls to an envpaste server.

use std::sync::Arc;
use std::time::Duration;

use envpaste_protocol::{CreateRequest, CreateResponse, EncryptedPayload, ErrorBody, StatusResponse};
use serde::de::DeserializeOwned;
use ureq::http::Response;
use ureq::tls::TlsConfig;
use ureq::{Agent, config::ConfigBuilder, typestate::AgentScope};

use crate::{Failure, Result};

const USER_AGENT: &str = concat!("envpaste/", env!("CARGO_PKG_VERSION"));

/// Agent settings shared by every call: rustls with the ring provider and webpki roots.
///
/// rustls deprecates ring's provider for lacking post-quantum key exchange. Here TLS only carries
/// bearer tokens that die within hours and payloads that are already end-to-end encrypted with
/// X25519, so that buys nothing, while ring keeps the binary small and cross-compiles cleanly.
#[allow(deprecated)]
fn config() -> ConfigBuilder<AgentScope> {
    let tls = TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    Agent::config_builder().tls_config(tls)
}

pub struct Client {
    agent: Agent,
    base: String,
}

pub enum Status {
    Live(StatusResponse),
    Gone,
}

pub enum Pickup {
    Ready(EncryptedPayload),
    NotFilled,
    Gone,
}

type Resp = Response<ureq::Body>;

impl Client {
    pub fn new(base: &str) -> Client {
        let config = config()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(180)))
            .build();
        Client { agent: config.into(), base: base.trim_end_matches('/').to_string() }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn unreachable(&self, e: ureq::Error) -> Failure {
        Failure::error(format!("can't reach {}: {e}", self.base))
    }

    pub fn create(&self, agent_token: &str, req: &CreateRequest) -> Result<CreateResponse> {
        let mut resp = self
            .agent
            .post(self.url("/api/requests"))
            .header("User-Agent", USER_AGENT)
            .header("Authorization", format!("Bearer {agent_token}"))
            .send_json(req)
            .map_err(|e| self.unreachable(e))?;
        match resp.status().as_u16() {
            201 => read_json(&mut resp),
            401 => Err(Failure::error("the server refused the agent token (check ENVPASTE_TOKEN)")),
            _ => Err(server_error(&mut resp)),
        }
    }

    /// With `wait_secs > 0` the server holds the answer until the request is filled or the wait ends.
    pub fn status(&self, id: &str, pickup_token: &str, wait_secs: u64) -> Result<Status> {
        let path =
            if wait_secs > 0 { format!("/api/requests/{id}?wait={wait_secs}") } else { format!("/api/requests/{id}") };
        let mut resp = self.get(&path, pickup_token)?;
        match resp.status().as_u16() {
            200 => read_json(&mut resp).map(Status::Live),
            404 => Ok(Status::Gone),
            _ => Err(server_error(&mut resp)),
        }
    }

    pub fn payload(&self, id: &str, pickup_token: &str) -> Result<Pickup> {
        let mut resp = self.get(&format!("/api/requests/{id}/payload"), pickup_token)?;
        match resp.status().as_u16() {
            200 => read_json(&mut resp).map(Pickup::Ready),
            409 => Ok(Pickup::NotFilled),
            404 => Ok(Pickup::Gone),
            _ => Err(server_error(&mut resp)),
        }
    }

    /// Returns false when the request was already gone.
    pub fn cancel(&self, id: &str, pickup_token: &str) -> Result<bool> {
        let mut resp = self
            .agent
            .delete(self.url(&format!("/api/requests/{id}")))
            .header("User-Agent", USER_AGENT)
            .header("Authorization", format!("Bearer {pickup_token}"))
            .call()
            .map_err(|e| self.unreachable(e))?;
        match resp.status().as_u16() {
            204 => Ok(true),
            404 => Ok(false),
            _ => Err(server_error(&mut resp)),
        }
    }

    fn get(&self, path: &str, bearer: &str) -> Result<Resp> {
        self.agent
            .get(self.url(path))
            .header("User-Agent", USER_AGENT)
            .header("Authorization", format!("Bearer {bearer}"))
            .call()
            .map_err(|e| self.unreachable(e))
    }
}

fn read_json<T: DeserializeOwned>(resp: &mut Resp) -> Result<T> {
    resp.body_mut().read_json::<T>().map_err(|e| Failure::error(format!("unexpected answer from the server: {e}")))
}

fn server_error(resp: &mut Resp) -> Failure {
    let status = resp.status().as_u16();
    let detail = resp.body_mut().read_json::<ErrorBody>().map(|b| b.error).unwrap_or_default();
    Failure::error(if detail.is_empty() {
        format!("server error {status}")
    } else {
        format!("server error {status}: {detail}")
    })
}

/// Posts a notification about a new request. `format`: `text`, `ntfy` or `json`.
pub fn notify(url: &str, format: &str, text: &str, json: &serde_json::Value, fill_url: &str) -> Result<()> {
    let agent: Agent = config().timeout_global(Some(Duration::from_secs(15))).build().into();
    let req = agent.post(url).header("User-Agent", USER_AGENT);
    let sent = match format {
        "json" => req.send_json(json),
        "ntfy" => req
            .header("Title", "envpaste: secrets requested")
            .header("Click", fill_url)
            .header("Tags", "key")
            .header("Content-Type", "text/plain; charset=utf-8")
            .send(text),
        "text" => req.header("Content-Type", "text/plain; charset=utf-8").send(text),
        other => return Err(Failure::usage(format!("unknown notify format {other:?} (use text, ntfy or json)"))),
    };
    sent.map(|_| ()).map_err(|e| Failure::error(format!("notify webhook failed: {e}")))
}
