//! Atomic file writes with private permissions.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Writes `contents` to `path` through a temp file and a rename, so readers never see half a file.
///
/// A symlink is followed and its target rewritten. An existing file keeps its permissions;
/// a new one gets `new_mode` (Unix only).
pub fn write_atomic(path: &Path, contents: &[u8], new_mode: u32) -> std::io::Result<PathBuf> {
    let target = if path.exists() { fs::canonicalize(path)? } else { path.to_path_buf() };
    let dir = match target.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let name = target.file_name().ok_or_else(|| std::io::Error::other("not a file path"))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".envpaste-{}.tmp", std::process::id()));
    let tmp = dir.join(tmp_name);

    let mode = existing_mode(&target).unwrap_or(new_mode);
    let result = (|| {
        let mut f = open_private(&tmp, mode)?;
        f.write_all(contents)?;
        f.sync_all()?;
        fs::rename(&tmp, &target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map(|_| target)
}

#[cfg(unix)]
fn existing_mode(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).ok().map(|m| m.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn existing_mode(_: &Path) -> Option<u32> {
    None
}

#[cfg(unix)]
fn open_private(path: &Path, mode: u32) -> std::io::Result<fs::File> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let f = fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(path)?;
    // The process umask may have removed bits; set exactly what we want.
    f.set_permissions(fs::Permissions::from_mode(mode))?;
    Ok(f)
}

#[cfg(not(unix))]
fn open_private(path: &Path, _mode: u32) -> std::io::Result<fs::File> {
    fs::OpenOptions::new().write(true).create_new(true).open(path)
}

/// Creates `dir` (and parents), private to the user on Unix.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn temp_dir(tag: &str) -> PathBuf {
    let mut b = [0u8; 6];
    getrandom::fill(&mut b).unwrap();
    let d = std::env::temp_dir().join(format!("envpaste-test-{tag}-{}", envpaste_protocol::b64_encode(&b)));
    fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_new_file_private_and_keeps_existing_mode() {
        let d = temp_dir("files");
        let p = d.join(".env");
        write_atomic(&p, b"A=1\n", 0o600).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "A=1\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
            fs::set_permissions(&p, fs::Permissions::from_mode(0o640)).unwrap();
            write_atomic(&p, b"A=2\n", 0o600).unwrap();
            assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o640);
        }
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "no temp files left behind");
        fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn follows_symlinks() {
        let d = temp_dir("link");
        fs::write(d.join("real.env"), "A=1\n").unwrap();
        std::os::unix::fs::symlink(d.join("real.env"), d.join(".env")).unwrap();
        write_atomic(&d.join(".env"), b"A=2\n", 0o600).unwrap();
        assert!(fs::symlink_metadata(d.join(".env")).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(d.join("real.env")).unwrap(), "A=2\n");
        fs::remove_dir_all(d).unwrap();
    }
}
