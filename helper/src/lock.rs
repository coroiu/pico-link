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

#[must_use]
pub fn default_path() -> PathBuf {
    std::env::temp_dir().join("pico-link-helper.lock")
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
}
