//! Persistent storage helpers for Fenovia.
//!
//! This module centralises the configuration path logic and provides crash-safe
//! JSON persistence. Files are written to a unique temporary sibling and then
//! atomically renamed into place so a crash or power loss cannot leave a
//! truncated or partially written state file behind.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Read an environment variable as a path, treating empty values as unset.
fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Return the user's home directory.
///
/// Checks `$HOME` first (Unix convention), then `$USERPROFILE` (Windows
/// convention). Empty values are ignored. Returns `None` when neither variable
/// is set to a non-empty value.
pub fn home_dir() -> Option<PathBuf> {
    env_path("HOME").or_else(|| env_path("USERPROFILE"))
}

/// Return the directory where downloaded files should be stored.
///
/// Resolves to `<home>/Downloads`. When no home directory can be determined,
/// falls back to `.` (the current working directory) so callers always receive
/// a usable path.
pub fn downloads_dir() -> PathBuf {
    home_dir()
        .map(|home| home.join("Downloads"))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Compute the persisted state file path from already-resolved env pieces.
///
/// `$XDG_CONFIG_HOME` takes precedence when it is set and non-empty. Otherwise
/// the base directory is `<home>/.config`, or `.` when no home is available.
/// The final path is always `<base>/fenovia/state.json`.
fn state_path_from(xdg_config_home: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    let base = xdg_config_home
        .unwrap_or_else(|| home.unwrap_or_else(|| PathBuf::from(".")).join(".config"));
    base.join("fenovia").join("state.json")
}

/// Return the path to Fenovia's persisted state file.
///
/// Honors `$XDG_CONFIG_HOME` when set to a non-empty value; an empty value is
/// treated as unset and falls back to `$HOME/.config`. If neither is available
/// the base directory is `.` (the current working directory). The result is
/// `<base>/fenovia/state.json`.
pub fn state_path() -> PathBuf {
    state_path_from(env_path("XDG_CONFIG_HOME"), home_dir())
}

/// Attempt to load and deserialize JSON from `path`.
///
/// Returns `None` if the file is missing, unreadable, empty, or contains
/// invalid JSON for `T`. Errors are intentionally swallowed; use this when a
/// missing or corrupt file is an expected condition.
pub fn try_load_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    if text.is_empty() {
        return None;
    }
    match serde_json::from_str(&text) {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!("[fenovia] state parse error: {error}");
            let backup = corrupt_backup_path(path);
            if !backup.exists() {
                let _ = fs::copy(path, &backup);
            }
            None
        }
    }
}

fn corrupt_backup_path(path: &Path) -> PathBuf {
    if path.extension().and_then(|value| value.to_str()) == Some("json") {
        path.with_extension("json.corrupt")
    } else {
        let mut os = path.as_os_str().to_os_string();
        os.push(".corrupt");
        PathBuf::from(os)
    }
}

#[cfg(unix)]
fn open_new_temp(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn open_new_temp(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

/// Load JSON from `path`, falling back to `T::default()` on any failure.
///
/// A missing, unreadable, empty, or corrupt file yields `T::default()` instead
/// of panicking. This is the recommended entry point for application state
/// where defaults are always valid.
pub fn load_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    try_load_json::<T>(path).unwrap_or_default()
}

/// Generate a uniqueness token from the current time in nanoseconds.
fn timestamp_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}

/// Serialize `value` as pretty-printed JSON and atomically write it to `path`.
///
/// The write sequence is:
/// 1. Create missing parent directories with [`fs::create_dir_all`].
/// 2. Serialize with [`serde_json::to_vec_pretty`]; serialization failures are
///    surfaced as [`io::ErrorKind::InvalidData`].
/// 3. Create a unique temporary file in the same directory as `path` named
///    `.<filename>.tmp.<pid>.<nanos>` using `create_new` so an existing file is
///    never clobbered.
/// 4. Write all bytes and call `sync_all()` to flush them to disk.
/// 5. Atomically rename the temporary file over `path`.
///
/// If any step fails, the temporary file is removed on a best-effort basis and
/// the original error is returned. On Unix the parent directory is fsynced
/// afterwards on a best-effort basis so the rename itself is durable; failures
/// there are ignored. No external crates beyond `serde`/`serde_json` are used.
pub fn save_json<T: serde::Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let data = serde_json::to_vec_pretty(value)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;

    let parent = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent)?;
    }

    let file_name = path.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "storage path has no file name")
    })?;

    let mut tmp_name = OsString::from(".");
    tmp_name.push(file_name);
    tmp_name.push(format!(".tmp.{}.{}", std::process::id(), timestamp_nanos()));

    let tmp_path = match parent {
        Some(parent) => parent.join(&tmp_name),
        None => PathBuf::from(&tmp_name),
    };

    let write_result = (|| -> io::Result<()> {
        let mut file = open_new_temp(&tmp_path)?;
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, path)?;
        Ok(())
    })();

    if let Err(error) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(error);
    }

    #[cfg(unix)]
    if let Some(parent) = parent {
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};
    use std::sync::atomic::{AtomicU64, Ordering};

    #[derive(Serialize, Deserialize, Default, PartialEq, Debug)]
    struct Sample {
        name: String,
        count: u32,
    }

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "fenovia-storage-test-{}-{}-{}-{}",
                label,
                std::process::id(),
                timestamp_nanos(),
                unique
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn file(&self, name: &str) -> PathBuf {
            self.path.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = TempDir::new("roundtrip");
        let path = dir.file("state.json");
        let value = Sample {
            name: "fenovia".to_string(),
            count: 7,
        };

        save_json(&path, &value).expect("save json");
        let loaded: Sample = load_json(&path);
        assert_eq!(loaded, value);

        let loaded_opt: Option<Sample> = try_load_json(&path);
        assert_eq!(loaded_opt, Some(value));
    }

    #[test]
    fn missing_file_returns_default_and_none() {
        let dir = TempDir::new("missing");
        let path = dir.file("does-not-exist.json");

        let loaded: Sample = load_json(&path);
        assert_eq!(loaded, Sample::default());

        let loaded_opt: Option<Sample> = try_load_json(&path);
        assert!(loaded_opt.is_none());
    }

    #[test]
    fn corrupt_file_returns_default_and_none() {
        let dir = TempDir::new("corrupt");
        let path = dir.file("state.json");
        fs::write(&path, "{ this is not valid json").expect("write corrupt file");

        let loaded: Sample = load_json(&path);
        assert_eq!(loaded, Sample::default());

        let loaded_opt: Option<Sample> = try_load_json(&path);
        assert!(loaded_opt.is_none());

        let backup = dir.file("state.json.corrupt");
        assert!(backup.exists());
        assert_eq!(
            fs::read_to_string(&backup).expect("read backup"),
            "{ this is not valid json"
        );
    }

    #[test]
    fn empty_file_returns_default_and_none() {
        let dir = TempDir::new("empty");
        let path = dir.file("state.json");
        fs::write(&path, "").expect("write empty file");

        let loaded: Sample = load_json(&path);
        assert_eq!(loaded, Sample::default());

        let loaded_opt: Option<Sample> = try_load_json(&path);
        assert!(loaded_opt.is_none());
        assert!(!dir.file("state.json.corrupt").exists());
    }

    #[test]
    fn save_overwrites_and_leaves_no_temp_files() {
        let dir = TempDir::new("overwrite");
        let path = dir.file("state.json");

        let first = Sample {
            name: "first".to_string(),
            count: 1,
        };
        let second = Sample {
            name: "second".to_string(),
            count: 2,
        };

        save_json(&path, &first).expect("save first");
        save_json(&path, &second).expect("save second");

        let loaded: Sample = load_json(&path);
        assert_eq!(loaded, second);

        let entries = fs::read_dir(&dir.path).expect("read temp dir");
        for entry in entries {
            let entry = entry.expect("dir entry");
            let name = entry.file_name();
            let name = name.to_string_lossy();
            assert!(
                !name.contains(".tmp."),
                "temporary file left behind: {}",
                name
            );
        }
    }

    #[test]
    fn save_creates_missing_parent_directories() {
        let dir = TempDir::new("parents");
        let path = dir.file("nested").join("deeper").join("state.json");
        let value = Sample {
            name: "nested".to_string(),
            count: 3,
        };

        save_json(&path, &value).expect("save nested json");
        assert_eq!(load_json::<Sample>(&path), value);
    }

    #[test]
    fn state_path_honors_xdg_config_home() {
        let xdg = PathBuf::from("/tmp/fenovia-xdg-config");
        let home = PathBuf::from("/tmp/fenovia-home");
        assert_eq!(
            state_path_from(Some(xdg.clone()), Some(home.clone())),
            xdg.join("fenovia").join("state.json")
        );
        assert_eq!(
            state_path_from(None, Some(home)),
            PathBuf::from("/tmp/fenovia-home")
                .join(".config")
                .join("fenovia")
                .join("state.json")
        );
        assert_eq!(
            state_path_from(None, None),
            PathBuf::from(".")
                .join(".config")
                .join("fenovia")
                .join("state.json")
        );
    }

    #[test]
    fn state_path_always_ends_with_fenovia_state_json() {
        let path = state_path();
        assert!(path.ends_with(Path::new("fenovia").join("state.json")));
    }
}
