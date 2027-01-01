//! Protects Fenovia's shared persisted profile from competing writers.
//!
//! Hold the returned guard for the entire browser process. The OS releases
//! the advisory lock on exit or crash. Do not remove the lock file: another
//! process might still hold a lock on its inode.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::Path;

pub struct ProfileLock {
    _file: File,
}

impl ProfileLock {
    pub fn acquire(state_path: &Path) -> io::Result<Self> {
        let dir = state_path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(dir)?;
        let lock_path = dir.join("profile.lock");
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&lock_path)?;
        file.try_lock().map_err(|error| {
            io::Error::other(format!(
                "cannot acquire Fenovia profile lock at {}: {error}. Another Fenovia window may be running",
                lock_path.display()
            ))
        })?;
        Ok(Self { _file: file })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn test_dir() -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "fenovia-profile-lock-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn second_writer_is_refused_until_first_releases_lock() {
        let dir = test_dir();
        let state = dir.join("state.json");
        let first = ProfileLock::acquire(&state).unwrap();
        assert!(ProfileLock::acquire(&state).is_err());
        drop(first);
        let next = ProfileLock::acquire(&state).unwrap();
        drop(next);
        assert!(dir.join("profile.lock").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn independent_profiles_can_be_open_at_the_same_time() {
        let dir = test_dir();
        let a = ProfileLock::acquire(&dir.join("a/state.json")).unwrap();
        let b = ProfileLock::acquire(&dir.join("b/state.json")).unwrap();
        drop((a, b));
        fs::remove_dir_all(dir).unwrap();
    }
}
