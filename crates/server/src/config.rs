//! Server configuration, read from `ENVPASTE_*` environment variables.

use std::time::Duration;

use crate::token::{Hash, hash};

/// Agent tokens shorter than this are refused.
pub const MIN_TOKEN_LEN: usize = 16;

#[derive(Debug, Clone)]
pub struct AgentToken {
    pub label: String,
    pub hash: Hash,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub listen: String,
    /// Base URL for fill links, without a trailing slash.
    pub public_url: String,
    pub agent_tokens: Vec<AgentToken>,
    pub default_ttl: Duration,
    pub max_ttl: Duration,
    pub default_reads: u32,
    pub max_reads: u32,
    pub max_open: usize,
}

/// Shortest TTL an agent may ask for.
pub const MIN_TTL: Duration = Duration::from_secs(60);

impl Config {
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let var = |k: &str| get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());

        let public_url = var("ENVPASTE_PUBLIC_URL")
            .ok_or("ENVPASTE_PUBLIC_URL is required (the address people open fill links at)")?;
        if !(public_url.starts_with("https://") || public_url.starts_with("http://")) {
            return Err("ENVPASTE_PUBLIC_URL must start with https:// or http://".into());
        }
        let agent_tokens =
            parse_tokens(&var("ENVPASTE_AGENT_TOKENS").ok_or("ENVPASTE_AGENT_TOKENS is required (label:token,...)")?)?;

        let dur = |k: &str, d: Duration| var(k).map_or(Ok(d), |v| parse_duration(&v).map_err(|e| format!("{k}: {e}")));
        let num =
            |k: &str, d: u64| var(k).map_or(Ok(d), |v| v.parse::<u64>().map_err(|_| format!("{k}: not a number")));

        let default_ttl = dur("ENVPASTE_DEFAULT_TTL", Duration::from_secs(30 * 60))?;
        let max_ttl = dur("ENVPASTE_MAX_TTL", Duration::from_secs(24 * 3600))?;
        let default_reads = num("ENVPASTE_DEFAULT_READS", 3)? as u32;
        let max_reads = num("ENVPASTE_MAX_READS", 10)? as u32;
        let max_open = num("ENVPASTE_MAX_OPEN", 100)? as usize;

        if default_ttl < MIN_TTL || default_ttl > max_ttl {
            return Err("ENVPASTE_DEFAULT_TTL must be between 1m and ENVPASTE_MAX_TTL".into());
        }
        if default_reads == 0 || default_reads > max_reads {
            return Err("ENVPASTE_DEFAULT_READS must be between 1 and ENVPASTE_MAX_READS".into());
        }
        if max_open == 0 {
            return Err("ENVPASTE_MAX_OPEN must be at least 1".into());
        }

        Ok(Config {
            listen: var("ENVPASTE_LISTEN").unwrap_or_else(|| "0.0.0.0:8080".into()),
            public_url: public_url.trim_end_matches('/').to_string(),
            agent_tokens,
            default_ttl,
            max_ttl,
            default_reads,
            max_reads,
            max_open,
        })
    }
}

/// `label:token[,label:token...]`
fn parse_tokens(s: &str) -> Result<Vec<AgentToken>, String> {
    let mut out: Vec<AgentToken> = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (label, token) = part.split_once(':').ok_or("ENVPASTE_AGENT_TOKENS entries must look like label:token")?;
        let ok_label = !label.is_empty()
            && label.len() <= 64
            && label.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        if !ok_label {
            return Err(format!("agent token label {label:?}: use 1-64 of A-Z a-z 0-9 - _ ."));
        }
        if token.len() < MIN_TOKEN_LEN {
            return Err(format!("agent token for {label} is shorter than {MIN_TOKEN_LEN} characters"));
        }
        if out.iter().any(|t| t.label == label) {
            return Err(format!("agent token label {label} is used twice"));
        }
        out.push(AgentToken { label: label.to_string(), hash: hash(token) });
    }
    if out.is_empty() {
        return Err("ENVPASTE_AGENT_TOKENS has no tokens".into());
    }
    Ok(out)
}

/// `90s`, `30m`, `24h`, `7d`, or plain seconds.
pub fn parse_duration(s: &str) -> Result<Duration, String> {
    let s = s.trim();
    let (num, mult) = match s.char_indices().last() {
        Some((i, 's')) => (&s[..i], 1),
        Some((i, 'm')) => (&s[..i], 60),
        Some((i, 'h')) => (&s[..i], 3600),
        Some((i, 'd')) => (&s[..i], 86400),
        _ => (s, 1),
    };
    let n: u64 = num.parse().map_err(|_| format!("bad duration {s:?} (use e.g. 90s, 30m, 24h)"))?;
    n.checked_mul(mult).map(Duration::from_secs).ok_or_else(|| format!("duration {s:?} is too large"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> Result<Config, String> {
        let m: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Config::from_lookup(|k| m.get(k).cloned())
    }

    const BASE: [(&str, &str); 2] =
        [("ENVPASTE_PUBLIC_URL", "https://paste.example/"), ("ENVPASTE_AGENT_TOKENS", "laptop:0123456789abcdef")];

    #[test]
    fn defaults() {
        let c = cfg(&BASE).unwrap();
        assert_eq!(c.public_url, "https://paste.example");
        assert_eq!(c.listen, "0.0.0.0:8080");
        assert_eq!(c.default_ttl, Duration::from_secs(1800));
        assert_eq!((c.default_reads, c.max_reads, c.max_open), (3, 10, 100));
        assert_eq!(c.agent_tokens[0].label, "laptop");
    }

    #[test]
    fn required_and_invalid() {
        assert!(cfg(&BASE[..1]).is_err(), "tokens required");
        assert!(cfg(&BASE[1..]).is_err(), "public url required");
        assert!(cfg(&[BASE[0], ("ENVPASTE_AGENT_TOKENS", "a:short")]).is_err());
        assert!(cfg(&[BASE[0], ("ENVPASTE_AGENT_TOKENS", "notoken")]).is_err());
        assert!(cfg(&[BASE[0], ("ENVPASTE_AGENT_TOKENS", "a:0123456789abcdef,a:0123456789abcdeX")]).is_err());
        assert!(cfg(&[("ENVPASTE_PUBLIC_URL", "paste.example"), BASE[1]]).is_err());
        assert!(cfg(&[BASE[0], BASE[1], ("ENVPASTE_DEFAULT_TTL", "10s")]).is_err());
        assert!(cfg(&[BASE[0], BASE[1], ("ENVPASTE_DEFAULT_READS", "11")]).is_err());
    }

    #[test]
    fn several_tokens() {
        let c = cfg(&[BASE[0], ("ENVPASTE_AGENT_TOKENS", " a:0123456789abcdef , b.c:fedcba9876543210 ")]).unwrap();
        let labels: Vec<_> = c.agent_tokens.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["a", "b.c"]);
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("90").unwrap(), Duration::from_secs(90));
        assert_eq!(parse_duration("90s").unwrap(), Duration::from_secs(90));
        assert_eq!(parse_duration("30m").unwrap(), Duration::from_secs(1800));
        assert_eq!(parse_duration("24h").unwrap(), Duration::from_secs(86400));
        assert_eq!(parse_duration("2d").unwrap(), Duration::from_secs(172800));
        assert!(parse_duration("").is_err());
        assert!(parse_duration("m").is_err());
        assert!(parse_duration("1x").is_err());
    }
}
