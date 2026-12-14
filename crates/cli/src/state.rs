//! Per-request local state: the private key and pickup token, so the agent only handles the id.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Failure, Result, files};

/// Local state is kept this long after a request expires, then removed.
const GRACE_SECS: u64 = 3600;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    pub id: String,
    pub server: String,
    pub pickup_token: String,
    /// X25519 private key, base64url.
    pub secret: String,
    /// Requested names, in order.
    pub keys: Vec<String>,
    pub title: String,
    pub check_code: String,
    pub fill_url: String,
    pub expires_at: u64,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn path(dir: &Path, id: &str) -> Result<PathBuf> {
    if !valid_id(id) {
        return Err(Failure::usage(format!("{id:?} is not a request id")));
    }
    Ok(dir.join(format!("{id}.json")))
}

pub fn save(dir: &Path, saved: &Saved) -> Result<()> {
    let p = path(dir, &saved.id)?;
    files::private_dir(dir).map_err(|e| Failure::error(format!("can't create {}: {e}", dir.display())))?;
    let json = serde_json::to_vec_pretty(saved).expect("serializable");
    files::write_atomic(&p, &json, 0o600).map_err(|e| Failure::error(format!("can't write {}: {e}", p.display())))?;
    Ok(())
}

pub fn load(dir: &Path, id: &str) -> Result<Saved> {
    let p = path(dir, id)?;
    let text = fs::read_to_string(&p).map_err(|_| {
        Failure::usage(format!(
            "no local record of request {id} in {}. Run pull/wait on the machine and user that ran `envpaste request`.",
            dir.display()
        ))
    })?;
    serde_json::from_str(&text).map_err(|e| Failure::error(format!("{} is damaged: {e}", p.display())))
}

pub fn remove(dir: &Path, id: &str) {
    if let Ok(p) = path(dir, id) {
        let _ = fs::remove_file(p);
    }
}

/// Removes records of requests that expired more than an hour ago.
pub fn cleanup(dir: &Path, now: u64) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let expired = fs::read_to_string(&p)
            .ok()
            .and_then(|t| serde_json::from_str::<Saved>(&t).ok())
            .is_none_or(|s| s.expires_at + GRACE_SECS < now);
        if expired {
            let _ = fs::remove_file(&p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(id: &str, expires_at: u64) -> Saved {
        Saved {
            id: id.into(),
            server: "https://s".into(),
            pickup_token: "p".into(),
            secret: "s".into(),
            keys: vec!["A".into()],
            title: String::new(),
            check_code: "0000-0000".into(),
            fill_url: "https://s/f/x".into(),
            expires_at,
        }
    }

    #[test]
    fn save_load_remove_cleanup() {
        let d = crate::files::temp_dir("state");
        save(&d, &saved("abc", 1000)).unwrap();
        save(&d, &saved("old", 10)).unwrap();
        assert_eq!(load(&d, "abc").unwrap().keys, ["A"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(d.join("abc.json")).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
        }
        cleanup(&d, 10 + GRACE_SECS + 1);
        assert!(load(&d, "old").is_err());
        assert!(load(&d, "abc").is_ok());
        remove(&d, "abc");
        assert!(load(&d, "abc").is_err());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn rejects_path_tricks() {
        let d = PathBuf::from("/tmp");
        for id in ["", "../x", "a/b", "a.json", &"a".repeat(65)] {
            assert!(load(&d, id).is_err_and(|f| f.code == crate::exit::USAGE), "{id}");
        }
    }
}
