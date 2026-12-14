//! The `envpaste` CLI: the agent's side of envpaste.

pub mod args;
pub mod client;
pub mod commands;
pub mod config;
pub mod dotenv;
pub mod files;
pub mod state;

/// A failed command: a message for stderr and a process exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: u8,
    pub message: String,
}

pub mod exit {
    pub const ERROR: u8 = 1;
    /// The request expired, was cancelled or has no reads left.
    pub const GONE: u8 = 2;
    /// `wait` gave up before the human submitted.
    pub const TIMEOUT: u8 = 3;
    pub const USAGE: u8 = 64;
}

impl Failure {
    pub fn error(message: impl Into<String>) -> Self {
        Failure { code: exit::ERROR, message: message.into() }
    }
    pub fn usage(message: impl Into<String>) -> Self {
        Failure { code: exit::USAGE, message: message.into() }
    }
    pub fn gone(id: &str) -> Self {
        Failure {
            code: exit::GONE,
            message: format!("request {id} is gone: it expired, was cancelled, or all its reads were used"),
        }
    }
}

pub type Result<T> = std::result::Result<T, Failure>;

pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// "30 min", "2 h 5 min", "45 s".
pub fn human_duration(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs.div_ceil(60)),
        _ if secs % 3600 < 60 => format!("{} h", secs / 3600),
        _ => format!("{} h {} min", secs / 3600, (secs % 3600) / 60),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn human_durations() {
        assert_eq!(super::human_duration(5), "5 s");
        assert_eq!(super::human_duration(1800), "30 min");
        assert_eq!(super::human_duration(1799), "30 min");
        assert_eq!(super::human_duration(7200), "2 h");
        assert_eq!(super::human_duration(7500), "2 h 5 min");
    }
}
