use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const MAX_RECORDS: usize = 200;
const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const PROGRESS_BYTES: u64 = 256 * 1024;
const PROGRESS_NOTIFY_INTERVAL: Duration = Duration::from_millis(200);
const BUFFER_SIZE: usize = 64 * 1024;
const MAX_ERROR_CHARS: usize = 160;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 10;
const COOKIE_TIMEOUT: Duration = Duration::from_secs(10);
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36 Fenovia/1.1";

/// A single download entry persisted by the shell.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct DownloadRecord {
    /// File name shown in the downloads UI (may include a deduplication suffix).
    pub name: String,
    /// Original download URL.
    pub url: String,
    /// Destination path on disk.
    pub path: String,
    /// Bytes written so far (final size once complete).
    pub size: u64,
    /// Current status: `downloading`, `complete`, `cancelled`, `interrupted`,
    /// `cancelling...`, or `failed: ...`.
    pub status: String,
    /// Caller-supplied clock label, for example `14:05`.
    pub when: String,
}

/// Answers which cookies the browser holds for exactly this URL, as the value of
/// a `Cookie` header. `None` when there are none.
type CookieLookup = dyn Fn(&url::Url) -> Option<String> + Send + Sync;

/// A worker's question to the UI thread, the only one that may ask Servo.
pub struct CookieRequest {
    pub url: url::Url,
    pub reply: mpsc::Sender<Option<String>>,
}

/// Ask through `requests` and wait for the answer. No answer counts as no cookie.
pub fn ask_for_cookies(
    requests: &mpsc::Sender<CookieRequest>,
    wake: impl Fn(),
    url: &url::Url,
) -> Option<String> {
    let (reply, answer) = mpsc::channel();
    let request = CookieRequest {
        url: url.clone(),
        reply,
    };
    requests.send(request).ok()?;
    wake();
    answer.recv_timeout(COOKIE_TIMEOUT).ok().flatten()
}

/// Owns download records, cancellation flags, and worker threads for one shell.
pub struct DownloadManager {
    dir: Arc<PathBuf>,
    records: Arc<Mutex<Vec<DownloadRecord>>>,
    cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    notify: Arc<dyn Fn() + Send + Sync>,
    cookies: Arc<CookieLookup>,
}

impl DownloadManager {
    /// Create a manager for `dir` from previously persisted `records` (newest
    /// first). Stale active records are recovered as `interrupted`; records are
    /// capped at 200. `notify` is called from worker threads whenever a
    /// download changes (throttled) and on completion.
    pub fn new<F>(dir: PathBuf, records: Vec<DownloadRecord>, notify: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        let recovered: Vec<DownloadRecord> = records
            .into_iter()
            .take(MAX_RECORDS)
            .map(|mut record| {
                if is_interrupted_status(&record.status) {
                    record.status = "interrupted".to_string();
                }
                record
            })
            .collect();
        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(notify);
        Self {
            dir: Arc::new(dir),
            records: Arc::new(Mutex::new(recovered)),
            cancels: Arc::new(Mutex::new(HashMap::new())),
            notify,
            cookies: Arc::new(|_: &url::Url| None),
        }
    }

    /// Send the cookies that `lookup` returns. Called on worker threads, once per
    /// request, also after a redirect. Without it downloads send no cookie.
    pub fn with_cookies<F>(mut self, lookup: F) -> Self
    where
        F: Fn(&url::Url) -> Option<String> + Send + Sync + 'static,
    {
        self.cookies = Arc::new(lookup);
        self
    }

    /// Return a snapshot of all records, newest first.
    pub fn records(&self) -> Vec<DownloadRecord> {
        lock_mutex(&self.records).clone()
    }

    /// Start downloading `url`. Derives a safe unique filename in the manager
    /// directory and returns the initial record. Non-http(s) URLs produce a
    /// failed record without spawning a worker thread.
    pub fn start(&self, url: &str, when: &str) -> DownloadRecord {
        let base_name = filename_from_url(url);
        let validation_failure: Option<String> = match url::Url::parse(url) {
            Ok(parsed) => match parsed.scheme() {
                "http" | "https" => {
                    if parsed.host_str().is_some() {
                        None
                    } else {
                        Some("missing host".to_string())
                    }
                }
                scheme => Some(format!("unsupported scheme '{}'", scheme)),
            },
            Err(_) => Some("invalid url".to_string()),
        };
        if let Some(reason) = validation_failure {
            let record = self.insert_failed_record(url, when, &base_name, &reason);
            (self.notify)();
            return record;
        }

        let (mut record, path, flag) = {
            let mut stored = lock_mutex(&self.records);
            let (name, path) = reserve_unique_path(self.dir.as_path(), &base_name, &stored);
            let path_string = path.to_string_lossy().into_owned();
            let record = DownloadRecord {
                name,
                url: url.to_string(),
                path: path_string.clone(),
                size: 0,
                status: "downloading".to_string(),
                when: when.to_string(),
            };
            stored.insert(0, record.clone());
            trim_records(&mut stored);
            let flag = Arc::new(AtomicBool::new(false));
            {
                let mut cancel_map = lock_mutex(&self.cancels);
                cancel_map.insert(path_string, Arc::clone(&flag));
            }
            (record, path, flag)
        };
        (self.notify)();

        let url_owned = url.to_string();
        let path_key = record.path.clone();
        let path_for_thread = path;
        let dir = Arc::clone(&self.dir);
        let records = Arc::clone(&self.records);
        let cancels = Arc::clone(&self.cancels);
        let notify = Arc::clone(&self.notify);
        let cookies = Arc::clone(&self.cookies);
        let flag_for_thread = Arc::clone(&flag);

        let spawn_result = std::thread::Builder::new()
            .name("fenovia-download".to_string())
            .spawn(move || {
                run_download(
                    &url_owned,
                    &path_for_thread,
                    &path_key,
                    dir.as_path(),
                    &records,
                    &cancels,
                    &*notify,
                    &*cookies,
                    &flag_for_thread,
                );
            });

        if spawn_result.is_err() {
            let status = "failed: could not start worker".to_string();
            {
                let mut stored = lock_mutex(&self.records);
                if let Some(existing) = stored.iter_mut().find(|item| item.path == record.path) {
                    existing.status = status.clone();
                }
                let mut cancel_map = lock_mutex(&self.cancels);
                cancel_map.remove(&record.path);
            }
            record.status = status;
            (self.notify)();
        }
        record
    }

    /// Request cancellation of the download with this path. Returns true if a
    /// record with this path was found.
    pub fn cancel(&self, path: &str) -> bool {
        let should_notify = {
            let mut stored = lock_mutex(&self.records);
            if !stored.iter().any(|record| record.path == path) {
                return false;
            }
            let flag = {
                let cancel_map = lock_mutex(&self.cancels);
                cancel_map.get(path).cloned()
            };
            let mut changed = false;
            if let Some(flag) = flag {
                flag.store(true, Ordering::Relaxed);
                changed = true;
                if let Some(record) = stored.iter_mut().find(|item| item.path == path) {
                    if record.status == "downloading" {
                        record.status = "cancelling...".to_string();
                    }
                }
            }
            changed
        };
        if should_notify {
            (self.notify)();
        }
        true
    }

    /// Remove the record with this path; returns true if it was removed. The
    /// file on disk is not deleted.
    pub fn remove(&self, path: &str) -> bool {
        let removed = {
            let mut stored = lock_mutex(&self.records);
            match stored.iter().position(|record| record.path == path) {
                Some(index) => {
                    let _ = stored.remove(index);
                    let mut cancel_map = lock_mutex(&self.cancels);
                    if let Some(flag) = cancel_map.remove(path) {
                        flag.store(true, Ordering::Relaxed);
                    }
                    true
                }
                None => false,
            }
        };
        if removed {
            (self.notify)();
        }
        removed
    }

    /// True if the manager's records differ from `records`.
    pub fn changed_from(&self, records: &[DownloadRecord]) -> bool {
        let current = self.records();
        if current.len() != records.len() {
            return true;
        }
        current
            .iter()
            .zip(records.iter())
            .any(|(left, right)| left != right)
    }

    fn insert_failed_record(
        &self,
        url: &str,
        when: &str,
        base_name: &str,
        message: &str,
    ) -> DownloadRecord {
        let status = format!("failed: {}", truncate_message(message, MAX_ERROR_CHARS));
        let mut stored = lock_mutex(&self.records);
        let (name, path) = reserve_unique_path(self.dir.as_path(), base_name, &stored);
        let record = DownloadRecord {
            name,
            url: url.to_string(),
            path: path.to_string_lossy().into_owned(),
            size: 0,
            status,
            when: when.to_string(),
        };
        stored.insert(0, record.clone());
        trim_records(&mut stored);
        record
    }
}

enum DownloadOutcome {
    Complete(u64),
    Cancelled(u64),
    Failed { message: String, bytes: u64 },
}

fn lock_mutex<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    match lock.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn is_interrupted_status(status: &str) -> bool {
    matches!(status, "downloading" | "queued" | "cancelling...")
}

fn is_active_status(status: &str) -> bool {
    matches!(status, "downloading" | "cancelling...")
}

fn trim_records(stored: &mut Vec<DownloadRecord>) {
    while stored.len() > MAX_RECORDS {
        let Some(index) = stored
            .iter()
            .rposition(|record| !is_active_status(&record.status))
        else {
            break;
        };
        stored.remove(index);
    }
}

fn filename_from_url(url: &str) -> String {
    let mut raw = String::new();
    match url::Url::parse(url) {
        Ok(parsed) => {
            if let Some(mut segments) = parsed.path_segments() {
                if let Some(last) = segments.next_back() {
                    raw = last.to_string();
                }
            }
        }
        Err(_) => {
            let without_fragment = url.split('#').next().unwrap_or(url);
            let without_query = without_fragment
                .split('?')
                .next()
                .unwrap_or(without_fragment);
            raw = without_query.rsplit('/').next().unwrap_or("").to_string();
        }
    }
    let decoded = if raw.is_empty() {
        String::new()
    } else {
        crate::url_util::percent_decode(&raw)
    };
    let candidate = if decoded.is_empty() {
        "download"
    } else {
        decoded.as_str()
    };
    let sanitized = crate::url_util::sanitize_filename(candidate);
    if sanitized.is_empty() {
        "download".to_string()
    } else {
        sanitized
    }
}

fn reserve_unique_path(
    dir: &Path,
    filename: &str,
    records: &[DownloadRecord],
) -> (String, PathBuf) {
    let base = if filename.is_empty() {
        "download"
    } else {
        filename
    };
    let base_path = Path::new(base);
    let stem = base_path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(base);
    let extension = base_path.extension().and_then(|value| value.to_str());
    let mut counter: u64 = 0;
    loop {
        let attempt = if counter == 0 {
            base.to_string()
        } else {
            match extension {
                Some(ext) => format!("{}-{}.{}", stem, counter, ext),
                None => format!("{}-{}", stem, counter),
            }
        };
        let candidate = crate::url_util::unique_path(dir, &attempt);
        let path_key = candidate.to_string_lossy().into_owned();
        let collides = records.iter().any(|record| record.path == path_key);
        if !collides && !candidate.exists() {
            let name = candidate
                .file_name()
                .and_then(|value| value.to_str())
                .map(|value| value.to_string())
                .unwrap_or_else(|| attempt.clone());
            return (name, candidate);
        }
        counter = counter.saturating_add(1);
        if counter > 1_000_000 {
            let fallback = format!("download-{}-{}", std::process::id(), counter);
            let candidate = crate::url_util::unique_path(dir, &fallback);
            let name = candidate
                .file_name()
                .and_then(|value| value.to_str())
                .map(|value| value.to_string())
                .unwrap_or_else(|| fallback.clone());
            return (name, candidate);
        }
    }
}

fn part_path_for(path: &Path) -> PathBuf {
    let mut part_os = path.as_os_str().to_os_string();
    part_os.push(".part");
    PathBuf::from(part_os)
}

fn create_part_file(part: &Path) -> std::io::Result<(std::fs::File, PathBuf)> {
    for attempt in 0..=100u32 {
        let candidate = if attempt == 0 {
            part.to_path_buf()
        } else {
            let mut os = part.as_os_str().to_os_string();
            os.push(format!(".{}", attempt));
            PathBuf::from(os)
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((file, candidate)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not create unique part file",
    ))
}

fn truncate_message(message: &str, max_chars: usize) -> String {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return "unknown error".to_string();
    }
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let mut out: String = trimmed.chars().take(keep).collect();
    out.push_str("...");
    out
}

/// Validate each redirect before any subsequent request or cookie lookup.
/// A download that has reached HTTPS must never silently downgrade to HTTP.
fn resolve_download_redirect(current: &url::Url, location: &str) -> Result<url::Url, String> {
    let next = current
        .join(location)
        .ok()
        .filter(|next| {
            matches!(next.scheme(), "http" | "https")
                && next.host_str().is_some()
                && next.username().is_empty()
                && next.password().is_none()
        })
        .ok_or_else(|| "request failed: invalid redirect".to_string())?;
    if current.scheme() == "https" && next.scheme() != "https" {
        return Err("request failed: insecure HTTPS-to-HTTP redirect blocked".to_string());
    }
    Ok(next)
}

/// Request `url` and follow redirects by hand, because every request needs its own
/// cookie lookup. A request to another host than the first one carries no cookie,
/// and neither does any request after it. `Ok(None)` means cancelled.
fn open_download(
    agent: &ureq::Agent,
    url: &str,
    cookies: &CookieLookup,
    cancel: &AtomicBool,
) -> Result<Option<ureq::http::Response<ureq::Body>>, String> {
    let mut current = url::Url::parse(url).map_err(|_| "invalid url".to_string())?;
    let first_host = current.host_str().map(str::to_string);
    let mut same_host = true;
    for _ in 0..=MAX_REDIRECTS {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        same_host = same_host && current.host_str() == first_host.as_deref();
        let mut request = agent.get(current.as_str());
        if same_host {
            let value =
                cookies(&current).and_then(|value| ureq::http::HeaderValue::from_str(&value).ok());
            if let Some(mut value) = value {
                value.set_sensitive(true);
                request = request.header(ureq::http::header::COOKIE, value);
            }
        }
        let response = request
            .call()
            .map_err(|error| format!("request failed: {}", error))?;
        if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            return Ok(Some(response));
        }
        let location = response
            .headers()
            .get(ureq::http::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| "request failed: invalid redirect".to_string())?;
        current = resolve_download_redirect(&current, location)?;
    }
    Err("request failed: too many redirects".to_string())
}

fn download_to_part<F>(
    url: &str,
    file: &mut std::fs::File,
    cookies: &CookieLookup,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> DownloadOutcome
where
    F: FnMut(u64),
{
    let mut builder = ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_per_read(Some(READ_TIMEOUT))
        .timeout_recv_response(Some(READ_TIMEOUT))
        .max_redirects(0)
        .user_agent(USER_AGENT)
        .accept("*/*")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        );
    if let Some(proxy) = ureq::Proxy::try_from_env() {
        builder = builder.proxy(Some(proxy));
    }
    let agent: ureq::Agent = builder.build().into();
    let mut response = match open_download(&agent, url, cookies, cancel) {
        Ok(Some(response)) => response,
        Ok(None) => return DownloadOutcome::Cancelled(0),
        Err(message) => return DownloadOutcome::Failed { message, bytes: 0 },
    };
    let mut body = response.body_mut().as_reader();
    let mut buffer = [0u8; BUFFER_SIZE];
    let mut total: u64 = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return DownloadOutcome::Cancelled(total);
        }
        match body.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                total = total.saturating_add(read as u64);
                if total > MAX_BYTES {
                    return DownloadOutcome::Failed {
                        message: "download exceeds 4 GiB limit".to_string(),
                        bytes: total,
                    };
                }
                if let Err(error) = file.write_all(&buffer[..read]) {
                    return DownloadOutcome::Failed {
                        message: format!("write failed: {}", error),
                        bytes: total,
                    };
                }
                on_progress(total);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return DownloadOutcome::Failed {
                    message: format!("read failed: {}", error),
                    bytes: total,
                }
            }
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return DownloadOutcome::Cancelled(total);
    }
    if let Err(error) = file.flush() {
        return DownloadOutcome::Failed {
            message: format!("flush failed: {}", error),
            bytes: total,
        };
    }
    if let Err(error) = file.sync_all() {
        return DownloadOutcome::Failed {
            message: format!("sync failed: {}", error),
            bytes: total,
        };
    }
    DownloadOutcome::Complete(total)
}

fn finish_record(
    records: &Mutex<Vec<DownloadRecord>>,
    cancels: &Mutex<HashMap<String, Arc<AtomicBool>>>,
    path_key: &str,
    status: &str,
    size: u64,
    notify: &(dyn Fn() + Send + Sync),
) {
    {
        let mut stored = lock_mutex(records);
        if let Some(record) = stored.iter_mut().find(|item| item.path == path_key) {
            record.size = size;
            record.status = status.to_string();
        }
        let mut cancel_map = lock_mutex(cancels);
        cancel_map.remove(path_key);
    }
    notify();
}

fn finalize_complete(
    records: &Mutex<Vec<DownloadRecord>>,
    cancels: &Mutex<HashMap<String, Arc<AtomicBool>>>,
    path_key: &str,
    part: &Path,
    final_path: &Path,
    bytes: u64,
    notify: &(dyn Fn() + Send + Sync),
) {
    {
        let mut stored = lock_mutex(records);
        let index = stored.iter().position(|record| record.path == path_key);
        let cancelled = {
            let cancel_map = lock_mutex(cancels);
            let flag_set = cancel_map
                .get(path_key)
                .map(|flag| flag.load(Ordering::Relaxed))
                .unwrap_or(false);
            let status_cancelling = index
                .map(|i| stored[i].status == "cancelling...")
                .unwrap_or(false);
            flag_set || status_cancelling
        };
        match index {
            Some(position) if !cancelled => {
                match std::fs::hard_link(part, final_path) {
                    Ok(()) => {
                        // The completed inode is now visible at the final name.
                        // Both paths were created in the same download directory.
                        let _ = std::fs::remove_file(part);
                        let record = &mut stored[position];
                        record.status = "complete".to_string();
                        record.size = bytes;
                    }
                    Err(error) => {
                        let status = format!(
                        "failed: {}",
                        truncate_message(&format!("publish download failed (destination is never overwritten): {}", error), MAX_ERROR_CHARS)
                    );
                        let record = &mut stored[position];
                        record.status = status;
                        record.size = bytes;
                        drop(stored);
                        let _ = std::fs::remove_file(part);
                        let mut cancel_map = lock_mutex(cancels);
                        cancel_map.remove(path_key);
                        notify();
                        return;
                    }
                }
            }
            Some(position) => {
                let record = &mut stored[position];
                if record.status != "cancelled" {
                    record.status = "cancelled".to_string();
                }
                record.size = bytes;
                drop(stored);
                let _ = std::fs::remove_file(part);
                let mut cancel_map = lock_mutex(cancels);
                cancel_map.remove(path_key);
                notify();
                return;
            }
            None => {
                drop(stored);
                let _ = std::fs::remove_file(part);
                let mut cancel_map = lock_mutex(cancels);
                cancel_map.remove(path_key);
                notify();
                return;
            }
        }
    }
    let mut cancel_map = lock_mutex(cancels);
    cancel_map.remove(path_key);
    drop(cancel_map);
    notify();
}

fn run_download(
    url: &str,
    path: &Path,
    path_key: &str,
    dir: &Path,
    records: &Mutex<Vec<DownloadRecord>>,
    cancels: &Mutex<HashMap<String, Arc<AtomicBool>>>,
    notify: &(dyn Fn() + Send + Sync),
    cookies: &CookieLookup,
    cancel: &AtomicBool,
) {
    let part_base = part_path_for(path);
    if let Err(error) = std::fs::create_dir_all(dir) {
        let _ = std::fs::remove_file(&part_base);
        let status = format!(
            "failed: {}",
            truncate_message(
                &format!("create directory failed: {}", error),
                MAX_ERROR_CHARS
            )
        );
        finish_record(records, cancels, path_key, &status, 0, notify);
        return;
    }
    let (mut file, part) = match create_part_file(&part_base) {
        Ok(created) => created,
        Err(error) => {
            let status = format!(
                "failed: {}",
                truncate_message(&format!("create file failed: {}", error), MAX_ERROR_CHARS)
            );
            finish_record(records, cancels, path_key, &status, 0, notify);
            return;
        }
    };

    let mut last_recorded: u64 = 0;
    let mut last_notify = Instant::now();
    let outcome = download_to_part(url, &mut file, cookies, cancel, |total| {
        if total >= last_recorded.saturating_add(PROGRESS_BYTES) {
            last_recorded = total;
            let updated = {
                let mut stored = lock_mutex(records);
                match stored.iter_mut().find(|item| item.path == path_key) {
                    Some(record)
                        if record.status == "downloading" || record.status == "cancelling..." =>
                    {
                        record.size = total;
                        true
                    }
                    _ => false,
                }
            };
            if updated && last_notify.elapsed() >= PROGRESS_NOTIFY_INTERVAL {
                last_notify = Instant::now();
                notify();
            }
        }
    });
    drop(file);

    match outcome {
        DownloadOutcome::Complete(bytes) => {
            finalize_complete(records, cancels, path_key, &part, path, bytes, notify);
        }
        DownloadOutcome::Cancelled(bytes) => {
            let _ = std::fs::remove_file(&part);
            finish_record(records, cancels, path_key, "cancelled", bytes, notify);
        }
        DownloadOutcome::Failed { message, bytes } => {
            let _ = std::fs::remove_file(&part);
            let status = format!("failed: {}", truncate_message(&message, MAX_ERROR_CHARS));
            finish_record(records, cancels, path_key, &status, bytes, notify);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Self {
            let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "fenovia-downloads-test-{}-{}-{}",
                label,
                std::process::id(),
                id
            ));
            let _ = std::fs::remove_dir_all(&path);
            let created = std::fs::create_dir_all(&path);
            assert!(created.is_ok(), "failed to create temp test directory");
            Self { path }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn sample_record(path: &str, status: &str, size: u64) -> DownloadRecord {
        DownloadRecord {
            name: "file".to_string(),
            url: "https://example.com/file".to_string(),
            path: path.to_string(),
            size,
            status: status.to_string(),
            when: "12:00".to_string(),
        }
    }

    #[test]
    fn non_http_urls_fail_without_spawning_workers() {
        let dir = TestDir::new("non-http");
        let manager = DownloadManager::new(dir.path.clone(), Vec::new(), || {});
        let record = manager.start("file:///etc/passwd", "12:00");
        assert!(record.status.starts_with("failed: "));
        assert_eq!(record.size, 0);
        assert_eq!(record.url, "file:///etc/passwd");
        assert_eq!(record.when, "12:00");
        assert_eq!(manager.records().len(), 1);
        assert_eq!(manager.records()[0], record);

        let script = manager.start("javascript:alert(1)", "12:01");
        assert!(script.status.starts_with("failed: "));
        assert_eq!(manager.records().len(), 2);
    }

    #[test]
    fn recovers_stale_records_and_caps_at_200() {
        let dir = TestDir::new("recover");
        let mut seed = Vec::new();
        seed.push(sample_record("/tmp/a", "downloading", 1234));
        seed.push(sample_record("/tmp/b", "queued", 99));
        seed.push(sample_record("/tmp/c", "cancelling...", 12));
        seed.push(sample_record("/tmp/d", "complete", 500));
        for index in 4..205 {
            seed.push(sample_record(
                &format!("/tmp/file-{}", index),
                "complete",
                index as u64,
            ));
        }
        assert_eq!(seed.len(), 205);
        let manager = DownloadManager::new(dir.path.clone(), seed, || {});
        let records = manager.records();
        assert_eq!(records.len(), 200);
        assert_eq!(records[0].path, "/tmp/a");
        assert_eq!(records[0].status, "interrupted");
        assert_eq!(records[0].size, 1234);
        assert_eq!(records[1].status, "interrupted");
        assert_eq!(records[2].status, "interrupted");
        assert_eq!(records[3].status, "complete");
        assert_eq!(records[199].path, "/tmp/file-199");
    }

    #[test]
    fn cancel_unknown_and_remove_finished() {
        let dir = TestDir::new("cancel-remove");
        let seed = vec![
            sample_record("/tmp/finished", "complete", 42),
            sample_record("/tmp/other", "failed: nope", 0),
        ];
        let manager = DownloadManager::new(dir.path.clone(), seed, || {});
        assert!(!manager.cancel("/tmp/unknown"));
        assert!(manager.cancel("/tmp/finished"));
        assert_eq!(manager.records()[0].status, "complete");
        assert!(manager.remove("/tmp/finished"));
        assert!(!manager.remove("/tmp/finished"));
        assert_eq!(manager.records().len(), 1);
        assert_eq!(manager.records()[0].path, "/tmp/other");
    }

    #[test]
    fn changed_from_detects_changes() {
        let dir = TestDir::new("changed");
        let seed = vec![sample_record("/tmp/x", "complete", 10)];
        let manager = DownloadManager::new(dir.path.clone(), seed.clone(), || {});
        assert!(!manager.changed_from(&seed));
        assert!(manager.changed_from(&[]));
        let mut changed = seed.clone();
        changed[0].size = 11;
        assert!(manager.changed_from(&changed));
    }

    #[test]
    fn trim_records_keeps_active_records() {
        let mut records = vec![
            sample_record("/tmp/a", "downloading", 0),
            sample_record("/tmp/b", "complete", 1),
            sample_record("/tmp/c", "cancelling...", 2),
            sample_record("/tmp/d", "complete", 3),
        ];
        trim_records(&mut records);
        assert_eq!(records.len(), 4);
        let mut many = vec![
            sample_record("/tmp/new", "downloading", 0),
            sample_record("/tmp/mid", "complete", 1),
        ];
        for index in 0..MAX_RECORDS {
            many.push(sample_record(
                &format!("/tmp/old-{}", index),
                "complete",
                index as u64,
            ));
        }
        trim_records(&mut many);
        assert_eq!(many.len(), MAX_RECORDS);
        assert_eq!(many[0].path, "/tmp/new");
        assert_eq!(many[1].path, "/tmp/mid");

        let mut all_active = Vec::new();
        for index in 0..=MAX_RECORDS {
            all_active.push(sample_record(
                &format!("/tmp/active-{}", index),
                "downloading",
                index as u64,
            ));
        }
        trim_records(&mut all_active);
        assert_eq!(all_active.len(), MAX_RECORDS + 1);
    }

    #[test]
    fn create_part_file_uses_create_new_and_unique_suffix() {
        let dir = TestDir::new("part");
        let base = dir.path.join("file.bin.part");
        std::fs::write(&base, b"stale").expect("write stale part");
        let (mut file, actual) = create_part_file(&base).expect("create unique part");
        assert_eq!(actual, dir.path.join("file.bin.part.1"));
        assert_eq!(std::fs::read(&base).expect("read stale"), b"stale");
        std::io::Write::write_all(&mut file, b"new").expect("write new part");
        drop(file);
        assert_eq!(std::fs::read(&actual).expect("read new"), b"new");
    }

    #[test]
    fn cancel_sets_cancelling_only_with_flag() {
        let dir = TestDir::new("cancel-flag");
        let manager = DownloadManager::new(dir.path.clone(), Vec::new(), || {});
        let with_flag = sample_record("/tmp/active", "downloading", 0);
        let without_flag = sample_record("/tmp/other-active", "downloading", 0);
        {
            let mut stored = lock_mutex(&manager.records);
            stored.push(with_flag);
            stored.push(without_flag);
            let mut cancel_map = lock_mutex(&manager.cancels);
            cancel_map.insert("/tmp/active".to_string(), Arc::new(AtomicBool::new(false)));
        }
        assert!(manager.cancel("/tmp/other-active"));
        {
            let stored = lock_mutex(&manager.records);
            let record = stored
                .iter()
                .find(|item| item.path == "/tmp/other-active")
                .expect("record");
            assert_eq!(record.status, "downloading");
        }
        assert!(manager.cancel("/tmp/active"));
        let stored = lock_mutex(&manager.records);
        let record = stored
            .iter()
            .find(|item| item.path == "/tmp/active")
            .expect("record");
        assert_eq!(record.status, "cancelling...");
        let cancel_map = lock_mutex(&manager.cancels);
        assert!(cancel_map["/tmp/active"].load(Ordering::Relaxed));
    }

    #[test]
    fn remove_sets_cancel_flag_and_removes_record() {
        let dir = TestDir::new("remove-active");
        let manager = DownloadManager::new(dir.path.clone(), Vec::new(), || {});
        let flag = Arc::new(AtomicBool::new(false));
        {
            let mut stored = lock_mutex(&manager.records);
            stored.push(sample_record("/tmp/active", "downloading", 0));
            let mut cancel_map = lock_mutex(&manager.cancels);
            cancel_map.insert("/tmp/active".to_string(), Arc::clone(&flag));
        }
        assert!(manager.remove("/tmp/active"));
        assert!(flag.load(Ordering::Relaxed));
        assert!(manager.records().is_empty());
        assert!(lock_mutex(&manager.cancels).is_empty());
    }

    #[test]
    fn finalize_complete_skips_removed_or_cancelled_records() {
        let dir = TestDir::new("finalize");
        let records = Mutex::new(Vec::new());
        let cancels = Mutex::new(HashMap::new());
        let part = dir.path.join("file.part");
        let final_path = dir.path.join("file");
        std::fs::write(&part, b"data").expect("write part");
        finalize_complete(
            &records,
            &cancels,
            "/tmp/file",
            &part,
            &final_path,
            4,
            &|| {},
        );
        assert!(!part.exists());
        assert!(!final_path.exists());

        let mut stored = records.lock().expect("lock");
        stored.push(sample_record("/tmp/file", "cancelling...", 0));
        drop(stored);
        let part2 = dir.path.join("file2.part");
        let final2 = dir.path.join("file2");
        std::fs::write(&part2, b"data").expect("write part");
        finalize_complete(&records, &cancels, "/tmp/file", &part2, &final2, 4, &|| {});
        assert!(!part2.exists());
        assert!(!final2.exists());
        let stored = records.lock().expect("lock");
        assert_eq!(stored[0].status, "cancelled");
        assert_eq!(stored[0].size, 4);
    }

    #[test]
    fn finalization_never_overwrites_a_file_created_during_download() {
        let dir = TestDir::new("no-clobber");
        let final_path = dir.path.join("report.pdf");
        let part = dir.path.join("report.pdf.part");
        std::fs::write(&part, b"new download").unwrap();
        std::fs::write(&final_path, b"existing user's file").unwrap();
        let key = final_path.to_string_lossy().into_owned();
        let records = Mutex::new(vec![sample_record(&key, "downloading", 12)]);
        let cancels = Mutex::new(HashMap::new());
        finalize_complete(&records, &cancels, &key, &part, &final_path, 12, &|| {});
        assert_eq!(std::fs::read(&final_path).unwrap(), b"existing user's file");
        assert!(!part.exists());
        assert!(lock_mutex(&records)[0].status.starts_with("failed:"));
    }

    #[test]
    fn redirect_policy_rejects_downgrade_and_credentials() {
        let secure = url::Url::parse("https://example.test/a").unwrap();
        let insecure = url::Url::parse("http://example.test/a").unwrap();
        assert!(resolve_download_redirect(&secure, "http://example.test/b")
            .unwrap_err()
            .contains("insecure"));
        assert!(resolve_download_redirect(&secure, "http://other.test/a").is_err());
        assert!(resolve_download_redirect(&secure, "https://user:pass@other.test/a").is_err());
        assert!(resolve_download_redirect(&secure, "file:///private").is_err());
        assert_eq!(
            resolve_download_redirect(&secure, "/b").unwrap().as_str(),
            "https://example.test/b"
        );
        assert_eq!(
            resolve_download_redirect(&insecure, "https://example.test/b")
                .unwrap()
                .as_str(),
            "https://example.test/b"
        );
        assert!(resolve_download_redirect(&insecure, "/local-download").is_ok());
    }

    #[test]
    fn sanitized_names_and_unique_paths_use_temp_dir() {
        let dir = TestDir::new("unique");
        assert_eq!(
            filename_from_url("https://example.com/files/report.pdf?token=1"),
            "report.pdf"
        );
        assert_eq!(
            filename_from_url("https://example.com/files/My%20Report.pdf"),
            "My Report.pdf"
        );
        assert_eq!(filename_from_url("https://example.com/"), "download");
        let sanitized = crate::url_util::sanitize_filename("../evil?.txt");
        assert!(!sanitized.is_empty());
        assert!(!sanitized.contains('/'));
        assert!(!sanitized.contains('\\'));

        let first = dir.path.join("report.pdf");
        assert!(std::fs::write(&first, b"existing").is_ok());
        let unique = crate::url_util::unique_path(&dir.path, "report.pdf");
        assert_ne!(unique, first);

        let name = unique
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("report.pdf")
            .to_string();
        let existing_records = vec![DownloadRecord {
            name,
            url: "https://example.com/report.pdf".to_string(),
            path: unique.to_string_lossy().into_owned(),
            size: 1,
            status: "complete".to_string(),
            when: "12:00".to_string(),
        }];
        let (reserved_name, reserved) =
            reserve_unique_path(&dir.path, "report.pdf", &existing_records);
        assert_ne!(reserved, unique);
        assert_ne!(reserved, first);
        assert!(!reserved_name.is_empty());
        assert_eq!(reserved.parent(), Some(dir.path.as_path()));
    }

    /// Serve `replies` (request line prefix, response) on 127.0.0.1; returns the port
    /// and the requests seen, as "path cookie-header".
    fn serve(replies: Vec<(&'static str, String)>) -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut request = Vec::new();
                let mut byte = [0u8; 1];
                while !request.ends_with(b"\r\n\r\n") && matches!(stream.read(&mut byte), Ok(1)) {
                    request.push(byte[0]);
                }
                let request = String::from_utf8_lossy(&request).into_owned();
                let path = request.split(' ').nth(1).unwrap_or("").to_string();
                let cookie = request
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .filter(|(name, _)| name.eq_ignore_ascii_case("cookie"))
                    .map(|(_, value)| value.trim().to_string())
                    .collect::<Vec<_>>()
                    .join("|");
                lock_mutex(&log).push(format!("{path} {cookie}"));
                let reply = replies.iter().find(|(want, _)| *want == path);
                let ok = cookie == "sid=1" || !path.starts_with("/private");
                let reply = match reply {
                    Some((_, reply)) if ok => reply.clone(),
                    _ => "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string(),
                };
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (port, seen)
    }

    fn body(text: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            text.len(),
            text
        )
    }

    fn redirect(to: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    /// Run one download to its end; the lookup answers "sid=1" for every URL and logs it.
    fn fetch(label: &str, url: &str, with_cookie: bool) -> (DownloadRecord, Vec<String>, String) {
        let dir = TestDir::new(label);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&asked);
        let manager =
            DownloadManager::new(dir.path.clone(), Vec::new(), || {}).with_cookies(move |url| {
                lock_mutex(&log).push(url.to_string());
                with_cookie.then(|| "sid=1".to_string())
            });
        manager.start(url, "12:00");
        let start = Instant::now();
        while is_active_status(&manager.records()[0].status) {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "download did not end"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let record = manager.records()[0].clone();
        let text = std::fs::read_to_string(&record.path).unwrap_or_default();
        let asked = lock_mutex(&asked).clone();
        (record, asked, text)
    }

    #[test]
    fn cookie_opens_a_private_download_and_its_absence_does_not() {
        let (port, seen) = serve(vec![("/private.zip", body("secret"))]);
        let url = format!("http://127.0.0.1:{port}/private.zip");
        let (record, asked, text) = fetch("cookie-yes", &url, true);
        assert_eq!(
            (record.status.as_str(), text.as_str()),
            ("complete", "secret")
        );
        assert_eq!(asked, [url.clone()]);
        let (record, _, text) = fetch("cookie-no", &url, false);
        assert!(record.status.contains("403"), "{}", record.status);
        assert_eq!(text, "");
        assert_eq!(*lock_mutex(&seen), ["/private.zip sid=1", "/private.zip "]);
    }

    #[test]
    fn redirect_on_the_same_host_asks_again_for_the_new_url() {
        let (port, seen) = serve(vec![
            ("/a.zip", redirect("/private.zip")),
            ("/private.zip", body("secret")),
        ]);
        let base = format!("http://127.0.0.1:{port}");
        let (record, asked, _) = fetch("same-host", &format!("{base}/a.zip"), true);
        assert_eq!(record.status, "complete");
        assert_eq!(
            asked,
            [format!("{base}/a.zip"), format!("{base}/private.zip")]
        );
        assert_eq!(*lock_mutex(&seen), ["/a.zip sid=1", "/private.zip sid=1"]);
    }

    #[test]
    fn redirect_to_another_host_and_back_carries_no_cookie() {
        let (back_port, back) = serve(vec![("/end.zip", body("open"))]);
        let end = format!("http://127.0.0.1:{back_port}/end.zip");
        let (other_port, other) = serve(vec![("/b.zip", redirect(&end))]);
        let to = format!("http://localhost:{other_port}/b.zip");
        let (port, first) = serve(vec![("/a.zip", redirect(&to))]);
        let url = format!("http://127.0.0.1:{port}/a.zip");
        let (record, asked, text) = fetch("cross-host", &url, true);
        assert_eq!(
            (record.status.as_str(), text.as_str()),
            ("complete", "open")
        );
        assert_eq!(asked, [url]);
        assert_eq!(*lock_mutex(&first), ["/a.zip sid=1"]);
        assert_eq!(*lock_mutex(&other), ["/b.zip "]);
        assert_eq!(*lock_mutex(&back), ["/end.zip "]);
    }

    #[test]
    fn endless_and_non_http_redirects_fail() {
        let (port, seen) = serve(vec![
            ("/loop.zip", redirect("/loop.zip")),
            ("/file.zip", redirect("file:///etc/passwd")),
        ]);
        let base = format!("http://127.0.0.1:{port}");
        let (record, _, _) = fetch("loop", &format!("{base}/loop.zip"), true);
        assert_eq!(record.status, "failed: request failed: too many redirects");
        assert_eq!(lock_mutex(&seen).len(), MAX_REDIRECTS + 1);
        let (record, _, _) = fetch("scheme", &format!("{base}/file.zip"), true);
        assert_eq!(record.status, "failed: request failed: invalid redirect");
    }
}
