//! envpaste relay server: holds one-time secret requests and their encrypted answers in memory.

pub mod api;
pub mod config;
pub mod store;
pub mod token;
pub mod web;

use std::sync::Arc;
use std::time::Duration;

pub use api::{AppState, router};

/// How often expired requests are removed.
pub const SWEEP_EVERY: Duration = Duration::from_secs(30);

pub fn spawn_sweeper(store: Arc<store::Store>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SWEEP_EVERY);
        loop {
            tick.tick().await;
            store.sweep();
        }
    });
}
