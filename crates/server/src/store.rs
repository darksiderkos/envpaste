//! In-memory request store. Nothing here touches the disk; a restart drops everything.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use envpaste_protocol::{
    CreateRequest, CreateResponse, EncryptedPayload, FillInfo, FillSubmit, KeySpec, RequestState, StatusResponse,
    check_code,
};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::config::{Config, MIN_TTL};
use crate::token::{self, Hash};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    BadRequest(String),
    Unauthorized,
    NotFound,
    /// The fill link was already used.
    Gone,
    /// The request exists but is not filled yet.
    NotFilled,
    TooManyOpen,
}

struct Entry {
    fill_hash: Hash,
    pickup_hash: Hash,
    title: String,
    requester: String,
    keys: Vec<KeySpec>,
    public_key: String,
    check_code: String,
    expires_at: u64,
    deadline: Instant,
    max_reads: u32,
    reads: u32,
    payload: Option<EncryptedPayload>,
    filled: Vec<String>,
    state: watch::Sender<RequestState>,
}

impl Entry {
    fn status(&self) -> StatusResponse {
        StatusResponse {
            state: *self.state.borrow(),
            filled: self.filled.clone(),
            expires_at: self.expires_at,
            reads_left: self.max_reads - self.reads,
        }
    }
}

#[derive(Default)]
struct Inner {
    by_id: HashMap<String, Entry>,
    /// Hash of the fill token → request id.
    by_fill: HashMap<Hash, String>,
}

impl Inner {
    fn remove(&mut self, id: &str) {
        if let Some(e) = self.by_id.remove(id) {
            self.by_fill.remove(&e.fill_hash);
        }
    }

    /// The entry, unless it has expired (then it is removed).
    fn live(&mut self, id: &str) -> Result<&mut Entry, Error> {
        let expired = self.by_id.get(id).ok_or(Error::NotFound)?.deadline <= Instant::now();
        if expired {
            self.remove(id);
            return Err(Error::NotFound);
        }
        Ok(self.by_id.get_mut(id).expect("checked above"))
    }

    fn authorized(&mut self, id: &str, pickup_token: &str) -> Result<&mut Entry, Error> {
        let e = self.live(id)?;
        if token::eq(&token::hash(pickup_token), &e.pickup_hash) { Ok(e) } else { Err(Error::Unauthorized) }
    }

    fn by_fill_token(&mut self, fill_token: &str) -> Result<(String, &mut Entry), Error> {
        let id = self.by_fill.get(&token::hash(fill_token)).ok_or(Error::NotFound)?.clone();
        let e = self.live(&id)?;
        Ok((id, e))
    }

    fn sweep(&mut self) -> usize {
        let now = Instant::now();
        let dead: Vec<String> =
            self.by_id.iter().filter(|(_, e)| e.deadline <= now).map(|(id, _)| id.clone()).collect();
        for id in &dead {
            self.remove(id);
        }
        dead.len()
    }
}

pub struct Store {
    default_ttl: Duration,
    max_ttl: Duration,
    default_reads: u32,
    max_reads: u32,
    max_open: usize,
    inner: Mutex<Inner>,
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Store {
    pub fn new(cfg: &Config) -> Self {
        Store {
            default_ttl: cfg.default_ttl,
            max_ttl: cfg.max_ttl,
            default_reads: cfg.default_reads,
            max_reads: cfg.max_reads,
            max_open: cfg.max_open,
            inner: Mutex::new(Inner::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A panic while holding the lock can't leave an entry half-written in a way that
        // matters more than losing the server, so keep serving.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn create(&self, req: CreateRequest, requester: &str, public_url: &str) -> Result<CreateResponse, Error> {
        let public_key = req.validate().map_err(Error::BadRequest)?;
        let ttl = req.ttl_seconds.map_or(self.default_ttl, Duration::from_secs);
        if ttl < MIN_TTL || ttl > self.max_ttl {
            return Err(Error::BadRequest(format!(
                "ttl_seconds must be between {} and {}",
                MIN_TTL.as_secs(),
                self.max_ttl.as_secs()
            )));
        }
        let max_reads = req.max_reads.unwrap_or(self.default_reads);
        if max_reads == 0 || max_reads > self.max_reads {
            return Err(Error::BadRequest(format!("max_reads must be between 1 and {}", self.max_reads)));
        }

        let mut inner = self.lock();
        inner.sweep();
        if inner.by_id.len() >= self.max_open {
            return Err(Error::TooManyOpen);
        }
        let mut id = token::random(16);
        while inner.by_id.contains_key(&id) {
            id = token::random(16);
        }
        let fill_token = token::random(16);
        let pickup_token = token::random(32);
        let code = check_code(&public_key);
        let expires_at = unix_now() + ttl.as_secs();
        let entry = Entry {
            fill_hash: token::hash(&fill_token),
            pickup_hash: token::hash(&pickup_token),
            title: req.title,
            requester: requester.to_string(),
            keys: req.keys,
            public_key: req.public_key,
            check_code: code.clone(),
            expires_at,
            deadline: Instant::now() + ttl,
            max_reads,
            reads: 0,
            payload: None,
            filled: Vec::new(),
            state: watch::Sender::new(RequestState::Pending),
        };
        inner.by_fill.insert(entry.fill_hash, id.clone());
        inner.by_id.insert(id.clone(), entry);

        Ok(CreateResponse {
            fill_url: format!("{public_url}/f/{fill_token}"),
            id,
            pickup_token,
            check_code: code,
            expires_at,
        })
    }

    /// Current status, plus a receiver that changes when the request is filled
    /// and closes when the request is removed.
    pub fn status(
        &self,
        id: &str,
        pickup_token: &str,
    ) -> Result<(StatusResponse, watch::Receiver<RequestState>), Error> {
        let mut inner = self.lock();
        let e = inner.authorized(id, pickup_token)?;
        Ok((e.status(), e.state.subscribe()))
    }

    /// The encrypted payload. Each call uses up one read; the request is removed after the last.
    pub fn payload(&self, id: &str, pickup_token: &str) -> Result<EncryptedPayload, Error> {
        let mut inner = self.lock();
        let e = inner.authorized(id, pickup_token)?;
        let payload = e.payload.clone().ok_or(Error::NotFilled)?;
        e.reads += 1;
        if e.reads >= e.max_reads {
            inner.remove(id);
        }
        Ok(payload)
    }

    pub fn cancel(&self, id: &str, pickup_token: &str) -> Result<(), Error> {
        let mut inner = self.lock();
        inner.authorized(id, pickup_token)?;
        inner.remove(id);
        Ok(())
    }

    pub fn fill_info(&self, fill_token: &str) -> Result<FillInfo, Error> {
        let mut inner = self.lock();
        let (id, e) = inner.by_fill_token(fill_token)?;
        if e.payload.is_some() {
            return Err(Error::Gone);
        }
        Ok(FillInfo {
            id,
            title: e.title.clone(),
            requester: e.requester.clone(),
            keys: e.keys.clone(),
            public_key: e.public_key.clone(),
            check_code: e.check_code.clone(),
            expires_at: e.expires_at,
        })
    }

    pub fn fill_submit(&self, fill_token: &str, submit: FillSubmit) -> Result<(), Error> {
        let mut inner = self.lock();
        let (_, e) = inner.by_fill_token(fill_token)?;
        if e.payload.is_some() {
            return Err(Error::Gone);
        }
        submit.validate(&e.keys).map_err(Error::BadRequest)?;
        e.payload = Some(submit.payload);
        e.filled = submit.filled;
        e.state.send_replace(RequestState::Filled);
        Ok(())
    }

    /// Removes expired requests. Returns how many were removed.
    pub fn sweep(&self) -> usize {
        self.lock().sweep()
    }

    pub fn open(&self) -> usize {
        self.lock().by_id.len()
    }
}
