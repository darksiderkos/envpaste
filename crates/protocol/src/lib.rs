//! Wire types and shared rules for envpaste.
//!
//! The server, the CLI and the fill page all speak this format. Binary values
//! (public keys, nonces, ciphertext) travel as unpadded base64url strings.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(feature = "crypto")]
pub mod crypto;

/// Protocol label, used as HKDF info prefix and AES-GCM additional data prefix.
pub const PROTOCOL: &str = "envpaste/v1";

pub const MAX_KEYS: usize = 50;
pub const MAX_NAME_LEN: usize = 128;
pub const MAX_HINT_LEN: usize = 500;
pub const MAX_PATTERN_LEN: usize = 200;
pub const MAX_TITLE_LEN: usize = 200;
/// Largest plaintext the page may encrypt, in bytes.
pub const MAX_PLAINTEXT: usize = 64 * 1024;
/// AES-GCM tag length.
pub const TAG_LEN: usize = 16;
pub const PUBLIC_KEY_LEN: usize = 32;
pub const NONCE_LEN: usize = 12;

/// One secret the agent asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeySpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// A JavaScript regular expression. Only the fill page evaluates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub optional: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// `POST /api/requests`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRequest {
    #[serde(default)]
    pub title: String,
    pub keys: Vec<KeySpec>,
    /// The CLI's X25519 public key for this request.
    pub public_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_reads: Option<u32>,
}

/// Answer to `POST /api/requests`. The pickup token is only ever sent here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateResponse {
    pub id: String,
    pub fill_url: String,
    pub pickup_token: String,
    pub check_code: String,
    /// Unix seconds.
    pub expires_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestState {
    Pending,
    Filled,
}

/// `GET /api/requests/{id}`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusResponse {
    pub state: RequestState,
    /// Names the human filled. Empty while pending.
    pub filled: Vec<String>,
    pub expires_at: u64,
    pub reads_left: u32,
}

/// `GET /api/fill/{token}`: what the page needs to draw the form. Never values.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FillInfo {
    pub id: String,
    pub title: String,
    pub requester: String,
    pub keys: Vec<KeySpec>,
    pub public_key: String,
    pub check_code: String,
    pub expires_at: u64,
}

/// The page's encrypted answer, as stored by the server and returned to the CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedPayload {
    pub ephemeral_public_key: String,
    pub nonce: String,
    pub ciphertext: String,
}

/// `POST /api/fill/{token}`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FillSubmit {
    #[serde(flatten)]
    pub payload: EncryptedPayload,
    /// Names the human filled. Informational: the server can't read the ciphertext.
    pub filled: Vec<String>,
}

/// Body of every error response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: String,
}

pub fn b64_encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s).ok()
}

/// Short fingerprint of a request's public key, e.g. `4F9A-21C7`.
///
/// The CLI prints it and the page shows it; if they differ, someone swapped the key.
pub fn check_code(public_key: &[u8]) -> String {
    let h = Sha256::digest(public_key);
    format!("{:02X}{:02X}-{:02X}{:02X}", h[0], h[1], h[2], h[3])
}

/// `90s`, `30m`, `24h`, `7d`, or plain seconds.
pub fn parse_duration(s: &str) -> Result<std::time::Duration, String> {
    let s = s.trim();
    let (num, mult) = match s.char_indices().last() {
        Some((i, 's')) => (&s[..i], 1),
        Some((i, 'm')) => (&s[..i], 60),
        Some((i, 'h')) => (&s[..i], 3600),
        Some((i, 'd')) => (&s[..i], 86400),
        _ => (s, 1),
    };
    let n: u64 = num.parse().map_err(|_| format!("bad duration {s:?} (use e.g. 90s, 30m, 24h)"))?;
    n.checked_mul(mult).map(std::time::Duration::from_secs).ok_or_else(|| format!("duration {s:?} is too large"))
}

/// `^[A-Za-z_][A-Za-z0-9_]*$`, at most [`MAX_NAME_LEN`] bytes.
pub fn valid_key_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    name.len() <= MAX_NAME_LEN && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn decode_len(field: &str, value: &str, len: usize) -> Result<Vec<u8>, String> {
    match b64_decode(value) {
        Some(b) if b.len() == len => Ok(b),
        _ => Err(format!("{field} must be {len} bytes of base64url")),
    }
}

impl CreateRequest {
    /// Checks everything except TTL and read limits, which depend on server config.
    /// Returns the decoded public key.
    pub fn validate(&self) -> Result<Vec<u8>, String> {
        if self.title.chars().count() > MAX_TITLE_LEN {
            return Err(format!("title is longer than {MAX_TITLE_LEN} characters"));
        }
        if self.keys.is_empty() {
            return Err("keys is empty".into());
        }
        if self.keys.len() > MAX_KEYS {
            return Err(format!("more than {MAX_KEYS} keys"));
        }
        let mut seen = std::collections::HashSet::new();
        for k in &self.keys {
            if !valid_key_name(&k.name) {
                return Err(format!("invalid key name {:?}", k.name));
            }
            if !seen.insert(k.name.as_str()) {
                return Err(format!("duplicate key name {}", k.name));
            }
            if k.hint.as_deref().is_some_and(|h| h.chars().count() > MAX_HINT_LEN) {
                return Err(format!("hint for {} is longer than {MAX_HINT_LEN} characters", k.name));
            }
            if k.pattern.as_deref().is_some_and(|p| p.chars().count() > MAX_PATTERN_LEN) {
                return Err(format!("pattern for {} is longer than {MAX_PATTERN_LEN} characters", k.name));
            }
        }
        decode_len("public_key", &self.public_key, PUBLIC_KEY_LEN)
    }
}

impl FillSubmit {
    /// Checks sizes and that `filled` names exactly what the request allows:
    /// every required key, no unknown key, no duplicates.
    pub fn validate(&self, keys: &[KeySpec]) -> Result<(), String> {
        let p = &self.payload;
        decode_len("ephemeral_public_key", &p.ephemeral_public_key, PUBLIC_KEY_LEN)?;
        decode_len("nonce", &p.nonce, NONCE_LEN)?;
        match b64_decode(&p.ciphertext) {
            Some(c) if c.len() >= TAG_LEN && c.len() <= MAX_PLAINTEXT + TAG_LEN => {}
            _ => return Err("ciphertext is missing, malformed or too large".into()),
        }
        let mut seen = std::collections::HashSet::new();
        for name in &self.filled {
            if !keys.iter().any(|k| &k.name == name) {
                return Err(format!("unknown key {name}"));
            }
            if !seen.insert(name.as_str()) {
                return Err(format!("duplicate key {name}"));
            }
        }
        if let Some(k) = keys.iter().find(|k| !k.optional && !seen.contains(k.name.as_str())) {
            return Err(format!("required key {} is not filled", k.name));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str, optional: bool) -> KeySpec {
        KeySpec { name: name.into(), hint: None, pattern: None, optional }
    }

    fn create(keys: Vec<KeySpec>) -> CreateRequest {
        CreateRequest { title: "t".into(), keys, public_key: b64_encode(&[7; 32]), ttl_seconds: None, max_reads: None }
    }

    fn submit(filled: &[&str]) -> FillSubmit {
        FillSubmit {
            payload: EncryptedPayload {
                ephemeral_public_key: b64_encode(&[1; 32]),
                nonce: b64_encode(&[2; 12]),
                ciphertext: b64_encode(&[3; 40]),
            },
            filled: filled.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("90").unwrap(), std::time::Duration::from_secs(90));
        assert_eq!(parse_duration("90s").unwrap(), std::time::Duration::from_secs(90));
        assert_eq!(parse_duration("30m").unwrap(), std::time::Duration::from_secs(1800));
        assert_eq!(parse_duration("24h").unwrap(), std::time::Duration::from_secs(86400));
        assert_eq!(parse_duration("2d").unwrap(), std::time::Duration::from_secs(172800));
        assert!(parse_duration("").is_err());
        assert!(parse_duration("m").is_err());
        assert!(parse_duration("1x").is_err());
    }

    #[test]
    fn key_names() {
        for ok in ["A", "_", "STRIPE_SECRET_KEY", "a1_b2"] {
            assert!(valid_key_name(ok), "{ok}");
        }
        for bad in ["", "1A", "A-B", "A B", "Ä", "A=B", &"A".repeat(129)] {
            assert!(!valid_key_name(bad), "{bad}");
        }
    }

    #[test]
    fn check_code_format() {
        let c = check_code(&[0u8; 32]);
        assert_eq!(c.len(), 9);
        assert_eq!(&c[4..5], "-");
        assert!(c.chars().all(|ch| ch == '-' || ch.is_ascii_hexdigit() && !ch.is_ascii_lowercase()));
        assert_ne!(c, check_code(&[1u8; 32]));
    }

    #[test]
    fn create_validation() {
        assert_eq!(create(vec![key("A", false)]).validate().unwrap(), vec![7; 32]);
        assert!(create(vec![]).validate().is_err());
        assert!(create(vec![key("A", false), key("A", true)]).validate().is_err());
        assert!(create(vec![key("bad-name", false)]).validate().is_err());
        assert!(create((0..51).map(|i| key(&format!("K{i}"), false)).collect()).validate().is_err());
        let mut r = create(vec![key("A", false)]);
        r.public_key = b64_encode(&[7; 31]);
        assert!(r.validate().is_err());
        let mut r = create(vec![key("A", false)]);
        r.title = "x".repeat(201);
        assert!(r.validate().is_err());
    }

    #[test]
    fn submit_validation() {
        let keys = vec![key("A", false), key("B", true)];
        assert!(submit(&["A"]).validate(&keys).is_ok());
        assert!(submit(&["A", "B"]).validate(&keys).is_ok());
        assert!(submit(&["B"]).validate(&keys).is_err(), "required A missing");
        assert!(submit(&["A", "C"]).validate(&keys).is_err(), "unknown key");
        assert!(submit(&["A", "A"]).validate(&keys).is_err(), "duplicate");
        let mut s = submit(&["A"]);
        s.payload.nonce = b64_encode(&[2; 11]);
        assert!(s.validate(&keys).is_err());
        let mut s = submit(&["A"]);
        s.payload.ciphertext = b64_encode(&vec![0; MAX_PLAINTEXT + TAG_LEN + 1]);
        assert!(s.validate(&keys).is_err());
    }

    #[test]
    fn fill_submit_wire_format_is_flat() {
        let v: serde_json::Value = serde_json::to_value(submit(&["A"])).unwrap();
        assert!(v.get("nonce").is_some() && v.get("filled").is_some());
    }
}
