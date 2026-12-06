//! Single-instance lock (protocol doc: "last HELLO wins on the device", so two
//! helpers would fight over iface 7; the second one must refuse to start).
//!
//! An advisory `flock` on a file in the temp dir, held for the process
//! lifetime. The OS drops it when the process dies, so a crash never leaves a
//! stale lock behind.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum LockError {
    /// Another helper holds the lock; `pid` is what it wrote, if readable.
    Held { pid: Option<String> },
    Io(std::io::Error),
}

/// Held until dropped.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

/// Lock file location: `$XDG_RUNTIME_DIR` when set (Linux: per-user, cleaned
/// at logout), otherwise the temp dir.
#[must_use]
pub fn path_in(xdg_runtime_dir: Option<&str>, temp: &Path) -> PathBuf {
    match xdg_runtime_dir.filter(|d| !d.is_empty()) {
        Some(d) => Path::new(d).join("pico-link-helper.lock"),
        None => temp.join("pico-link-helper.lock"),
    }
}

#[must_use]
pub fn default_path() -> PathBuf {
    let xdg = if cfg!(target_os = "linux") { std::env::var("XDG_RUNTIME_DIR").ok() } else { None };
    path_in(xdg.as_deref(), &std::env::temp_dir())
}

/// Is a helper running? `Some(pid)` (pid as written, if readable) when the
/// lock is held. Never takes the lock or modifies the file, so `status` cannot
/// disturb a running daemon.
#[must_use]
pub fn holder(path: &Path) -> Option<Option<String>> {
    let file = File::open(path).ok()?;
    match file.try_lock_shared() {
        Err(TryLockError::WouldBlock) => Some(std::fs::read_to_string(path).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())),
        _ => None,
    }
}

pub fn acquire(path: &Path) -> Result<InstanceLock, LockError> {
    let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).map_err(LockError::Io)?;
    match file.try_lock() {
        Ok(()) => {
            // Informational only; the lock itself is the authority.
            let _ = file.set_len(0);
            let _ = write!(file, "{}", std::process::id());
            Ok(InstanceLock { _file: file })
        }
        Err(TryLockError::WouldBlock) => Err(LockError::Held { pid: std::fs::read_to_string(path).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) }),
        Err(TryLockError::Error(e)) => Err(LockError::Io(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_is_refused_until_the_first_drops() {
        let p = std::env::temp_dir().join(format!("plh-test-{}.lock", std::process::id()));
        let first = acquire(&p).unwrap();
        match acquire(&p) {
            Err(LockError::Held { pid }) => assert_eq!(pid.as_deref(), Some(std::process::id().to_string().as_str())),
            other => panic!("expected Held, got {other:?}"),
        }
        drop(first);
        assert!(acquire(&p).is_ok());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn lock_path_prefers_xdg_runtime_dir() {
        let tmp = Path::new("/tmp");
        assert_eq!(path_in(Some("/run/user/1000"), tmp), Path::new("/run/user/1000/pico-link-helper.lock"));
        assert_eq!(path_in(None, tmp), Path::new("/tmp/pico-link-helper.lock"));
        assert_eq!(path_in(Some(""), tmp), Path::new("/tmp/pico-link-helper.lock"));
    }

    #[test]
    fn holder_sees_a_held_lock_without_disturbing_it() {
        let p = std::env::temp_dir().join(format!("plh-holder-{}.lock", std::process::id()));
        assert_eq!(holder(&p), None);
        let first = acquire(&p).unwrap();
        assert_eq!(holder(&p), Some(Some(std::process::id().to_string())));
        drop(first);
        assert_eq!(holder(&p), None);
        let _ = std::fs::remove_file(&p);
    }
}
