//! URL and address-bar helpers shared by the Fenovia shell.

use url::Url;

/// Supported search engine labels in cycle order.
pub const SEARCH_ENGINES: &[&str] = &["DuckDuckGo", "Google", "Bing", "Brave", "Startpage"];

const ALLOWED_SCHEMES: &[&str] = &["http", "https", "fenovia", "file", "about"];

const DANGEROUS_SCHEMES: &[&str] = &[
    "javascript",
    "data",
    "vbscript",
    "blob",
    "mailto",
    "tel",
    "sms",
    "ftp",
    "ws",
    "wss",
    "chrome",
    "chrome-extension",
    "moz-extension",
    "edge",
    "view-source",
    "jar",
    "magnet",
];

const DOWNLOAD_EXTENSIONS: &[&str] = &[
    ".zip", ".tar.gz", ".tgz", ".gz", ".xz", ".7z", ".rar", ".pdf", ".dmg", ".exe", ".msi", ".deb",
    ".rpm", ".iso", ".img", ".apk", ".mp4", ".mp3", ".mov", ".epub", ".tar.bz2", ".tar.xz",
    ".tar.zst", ".zst", ".pkg", ".msix", ".bin", ".odt", ".ods", ".odp", ".opus", ".flac", ".webm",
    ".m4a", ".m4v",
];

/// Returns the canonical display label for a search engine, defaulting to `"DuckDuckGo"`.
pub fn search_engine_label(engine: &str) -> &'static str {
    for &label in SEARCH_ENGINES {
        if engine.eq_ignore_ascii_case(label) {
            return label;
        }
    }
    "DuckDuckGo"
}

/// Returns the next search engine label in cycle order, or `"DuckDuckGo"` for an unknown engine.
pub fn next_search_engine(engine: &str) -> &'static str {
    for (index, &label) in SEARCH_ENGINES.iter().enumerate() {
        if engine.eq_ignore_ascii_case(label) {
            return SEARCH_ENGINES[(index + 1) % SEARCH_ENGINES.len()];
        }
    }
    "DuckDuckGo"
}

/// Builds a search URL for the given engine and query.
pub fn search_url(engine: &str, query: &str) -> String {
    let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    match search_engine_label(engine) {
        "Google" => format!("https://www.google.com/search?q={encoded}"),
        "Bing" => format!("https://www.bing.com/search?q={encoded}"),
        "Brave" => format!("https://search.brave.com/search?q={encoded}"),
        "Startpage" => format!("https://www.startpage.com/sp/search?query={encoded}"),
        _ => format!("https://duckduckgo.com/?q={encoded}"),
    }
}

/// Normalizes address-bar input into a navigable URL or a search URL.
pub fn normalize_address(text: &str, search_engine: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "fenovia://newtab".to_string();
    }

    let engine = search_engine_label(search_engine);

    if let Some(scheme) = scheme_prefix(trimmed) {
        if is_allowed_scheme(scheme) {
            let normalized = format!(
                "{}{}",
                scheme.to_ascii_lowercase(),
                &trimmed[scheme.len()..]
            );
            if is_http_scheme(scheme) {
                let after_scheme = &trimmed[scheme.len() + 1..];
                if after_scheme.starts_with("//") {
                    return normalized;
                }
                return search_url(engine, trimmed);
            }
            return normalized;
        }
        if is_dangerous_scheme(scheme)
            || !looks_like_host_and_port_after_scheme(trimmed, scheme.len())
        {
            return search_url(engine, trimmed);
        }
    }

    if trimmed.chars().any(|c| c.is_whitespace()) {
        return search_url(engine, trimmed);
    }

    let authority = host_port_part(trimmed);
    let parsed = split_host_port(authority);

    if authority.contains(':') && parsed.is_none() {
        return search_url(engine, trimmed);
    }

    if let Some((host, _port)) = parsed {
        if is_local_host(host) {
            if host.contains(':') && !trimmed.starts_with('[') {
                return format!("http://[{host}]");
            }
            return format!("http://{trimmed}");
        }
    }

    if let Some((_host, Some(_port))) = parsed {
        return format!("https://{trimmed}");
    }

    if looks_like_host_or_url(trimmed) {
        return format!("https://{trimmed}");
    }

    search_url(engine, trimmed)
}

/// Extracts the host from a URL and strips a leading `www.` prefix.
pub fn host_of(url: &str) -> String {
    match Url::parse(url) {
        Ok(parsed) => match parsed.host_str() {
            Some(host) => match host.strip_prefix("www.") {
                Some(rest) if rest.contains('.') => rest.to_string(),
                _ => host.to_string(),
            },
            None => url.to_string(),
        },
        Err(_) => url.to_string(),
    }
}

/// Result of applying the shared HTTPS-first navigation policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecureTarget {
    pub url: url::Url,
    pub upgraded: bool,
}

/// Normalized key for per-host session downgrade tracking.
pub fn navigation_host_key(host: &str) -> String {
    host.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// Shared HTTPS-first navigation policy.
pub fn secure_navigation_target(
    url: &url::Url,
    shield_https: bool,
    downgraded_hosts: &std::collections::HashSet<String>,
) -> SecureTarget {
    let mut target = url.clone();
    let mut upgraded = false;

    if shield_https && url.scheme() == "http" {
        if let Some(host) = url.host_str() {
            if !is_local_host(host)
                && !downgraded_hosts.contains(&navigation_host_key(host))
                && target.set_scheme("https").is_ok()
            {
                if target.port() == Some(80) {
                    let _ = target.set_port(None);
                }
                upgraded = true;
            }
        }
    }

    SecureTarget {
        url: target,
        upgraded,
    }
}

/// Returns whether a URL path ends with a known download file extension.
pub fn is_download_url(url: &str) -> bool {
    let parsed = match Url::parse(url) {
        Ok(parsed) => parsed,
        Err(_) => return false,
    };
    let path = parsed.path().to_ascii_lowercase();
    let segment = match path.rsplit('/').next() {
        Some(segment) => segment,
        None => return false,
    };
    DOWNLOAD_EXTENSIONS.iter().any(|extension| {
        segment.ends_with(*extension)
            && segment.len() > extension.len()
            && !segment[..segment.len() - extension.len()].is_empty()
    })
}

/// Decodes `%HH` percent-encoded byte sequences, leaving malformed sequences literal.
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                decoded.push((high << 4) | low);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Produces a safe, non-empty filename from a raw download name.
pub fn sanitize_filename(name: &str) -> String {
    let mut cleaned = String::with_capacity(name.len().min(240));
    for ch in name.chars() {
        let safe = if ch.is_ascii_control()
            || matches!(
                ch,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '%'
            ) {
            '_'
        } else if ch.is_alphanumeric()
            || matches!(
                ch,
                '.' | '-' | '_' | '+' | '(' | ')' | '[' | ']' | ' ' | '&' | ',' | '@' | '~' | '='
            )
        {
            ch
        } else {
            '_'
        };
        cleaned.push(safe);
    }

    let trimmed = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return "download".to_string();
    }

    let result = truncate_filename(trimmed);
    let final_result = result
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if final_result.is_empty() || final_result == "." || final_result == ".." {
        return "download".to_string();
    }
    if is_windows_reserved_name(&final_result) {
        format!("_{final_result}")
    } else {
        final_result
    }
}

/// Returns whether the filename stem matches a reserved Windows device name.
fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Picks a non-existing path inside `dir` for `filename` without creating it.
pub fn unique_path(dir: &std::path::Path, filename: &str) -> std::path::PathBuf {
    let safe_name = sanitize_filename(filename);
    let candidate = dir.join(&safe_name);
    if !candidate.exists() {
        return candidate;
    }

    let (stem, extension) = split_name_extension(&safe_name);
    for index in 1..=10_000u32 {
        let candidate_name = format!("{stem} ({index}){extension}");
        let candidate = dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }

    dir.join(format!("{stem} (10001){extension}"))
}

fn scheme_prefix(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_alphabetic() {
        return None;
    }
    let mut index = 1;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b':' {
            return Some(&text[..index]);
        }
        if !(byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'.' || byte == b'-') {
            return None;
        }
        index += 1;
    }
    None
}

fn is_allowed_scheme(scheme: &str) -> bool {
    ALLOWED_SCHEMES
        .iter()
        .any(|allowed| scheme.eq_ignore_ascii_case(*allowed))
}

fn is_http_scheme(scheme: &str) -> bool {
    scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
}

fn is_dangerous_scheme(scheme: &str) -> bool {
    DANGEROUS_SCHEMES
        .iter()
        .any(|dangerous| scheme.eq_ignore_ascii_case(*dangerous))
}

fn host_port_part(text: &str) -> &str {
    match text.find(|c| c == '/' || c == '?' || c == '#') {
        Some(index) => &text[..index],
        None => text,
    }
}

fn looks_like_host_and_port_after_scheme(text: &str, scheme_len: usize) -> bool {
    if scheme_len >= text.len() {
        return false;
    }
    let rest = &text[scheme_len + 1..];
    is_valid_port(host_port_part(rest))
}

fn is_valid_port(port: &str) -> bool {
    if port.is_empty() || port.len() > 5 {
        return false;
    }
    if !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    port.parse::<u16>().is_ok()
}

fn split_host_port(authority: &str) -> Option<(&str, Option<&str>)> {
    if authority.is_empty() {
        return None;
    }

    if authority.starts_with('[') {
        let close = match authority.find(']') {
            Some(index) => index,
            None => return None,
        };
        let host = &authority[1..close];
        if host.is_empty() {
            return None;
        }
        let rest = &authority[close + 1..];
        if rest.is_empty() {
            return Some((host, None));
        }
        if !rest.starts_with(':') {
            return None;
        }
        let port = &rest[1..];
        if is_valid_port(port) {
            return Some((host, Some(port)));
        }
        return None;
    }

    if authority == "::1" {
        return Some((authority, None));
    }

    match authority.find(':') {
        Some(index) => {
            let host = &authority[..index];
            let port = &authority[index + 1..];
            if host.is_empty() || port.contains(':') || !is_valid_port(port) {
                return None;
            }
            Some((host, Some(port)))
        }
        None => Some((authority, None)),
    }
}

pub fn is_local_host(host: &str) -> bool {
    let host = host
        .strip_prefix('[')
        .and_then(|stripped| stripped.strip_suffix(']'))
        .unwrap_or(host);
    let host = match host.strip_suffix('.') {
        Some(stripped) => stripped,
        None => host,
    };

    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }

    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        match ip {
            std::net::IpAddr::V4(v4) => return v4.is_loopback() || v4.is_private(),
            std::net::IpAddr::V6(v6) => return v6.is_loopback(),
        }
    }

    let lowered = host.to_ascii_lowercase();
    lowered.ends_with(".local") || lowered.ends_with(".localhost")
}

fn looks_like_host_or_url(text: &str) -> bool {
    if text.starts_with('.') || !text.contains('.') {
        return false;
    }
    if !text.chars().any(|c| c != '.') {
        return false;
    }
    let authority = host_port_part(text);
    !authority.is_empty() && !authority.starts_with('.')
}

fn truncate_filename(name: &str) -> String {
    let char_count = name.chars().count();
    if char_count <= 120 {
        return name.to_string();
    }

    let mut last_dot = None;
    for (index, ch) in name.chars().enumerate() {
        if ch == '.' && index > 0 {
            last_dot = Some(index);
        }
    }

    if let Some(dot_index) = last_dot {
        let extension_len = char_count - dot_index;
        if extension_len > 0 && extension_len <= 20 {
            let stem: String = name.chars().take(100).collect();
            let extension: String = name.chars().skip(dot_index).collect();
            return format!("{stem}{extension}");
        }
    }

    name.chars().take(120).collect()
}

fn split_name_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(index) if index > 0 => (&name[..index], &name[index..]),
        _ => (name, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_address_searches_text_and_handles_empty_input() {
        assert_eq!(normalize_address("   ", "DuckDuckGo"), "fenovia://newtab");
        let searched = normalize_address("hello world", "DuckDuckGo");
        assert_eq!(searched, search_url("DuckDuckGo", "hello world"));
        assert!(searched.starts_with("https://duckduckgo.com/?q="));
        assert!(!searched.contains(' '));
        assert!(normalize_address("hello world", "Google")
            .starts_with("https://www.google.com/search?q="));
    }

    #[test]
    fn normalize_address_detects_hosts_and_local_services() {
        assert_eq!(
            normalize_address("example.com", "DuckDuckGo"),
            "https://example.com"
        );
        assert_eq!(
            normalize_address("example.com/path?x=1", "DuckDuckGo"),
            "https://example.com/path?x=1"
        );
        assert_eq!(
            normalize_address("localhost:8080", "DuckDuckGo"),
            "http://localhost:8080"
        );
        assert_eq!(
            normalize_address("127.0.0.1:3000", "DuckDuckGo"),
            "http://127.0.0.1:3000"
        );
        assert_eq!(
            normalize_address("localhost", "DuckDuckGo"),
            "http://localhost"
        );
        assert_eq!(
            normalize_address("192.168.1.5", "DuckDuckGo"),
            "http://192.168.1.5"
        );
        assert_eq!(
            normalize_address("10.0.0.2", "DuckDuckGo"),
            "http://10.0.0.2"
        );
        assert_eq!(
            normalize_address("router.local", "DuckDuckGo"),
            "http://router.local"
        );
        assert_eq!(normalize_address("[::1]", "DuckDuckGo"), "http://[::1]");
        assert_eq!(normalize_address("::1", "DuckDuckGo"), "http://[::1]");
        assert_eq!(
            normalize_address("intranet:8080", "DuckDuckGo"),
            "https://intranet:8080"
        );
    }

    #[test]
    fn normalize_address_lowercases_allowed_schemes() {
        assert_eq!(
            normalize_address("FENOVIA://settings", "DuckDuckGo"),
            "fenovia://settings"
        );
        assert_eq!(
            normalize_address("HTTPS://Example.com/Path", "DuckDuckGo"),
            "https://Example.com/Path"
        );
        assert_eq!(
            normalize_address("about:blank", "DuckDuckGo"),
            "about:blank"
        );
    }

    #[test]
    fn is_local_host_matches_loopback_private_and_local_names() {
        assert!(is_local_host("localhost"));
        assert!(is_local_host("127.0.0.1"));
        assert!(is_local_host("192.168.1.5"));
        assert!(is_local_host("10.0.0.2"));
        assert!(is_local_host("::1"));
        assert!(is_local_host("[::1]"));
        assert!(is_local_host("router.local"));
        assert!(!is_local_host("localhost.evil.com"));
        assert!(!is_local_host("127.evil.com"));
        assert!(!is_local_host("example.com"));
        assert!(!is_local_host("8.8.8.8"));
    }

    #[test]
    fn normalize_address_blocks_dangerous_schemes() {
        let js = normalize_address("javascript:alert(1)", "DuckDuckGo");
        assert_eq!(js, search_url("DuckDuckGo", "javascript:alert(1)"));
        assert!(!js.starts_with("javascript:"));

        assert_eq!(
            normalize_address("data:text/html,hi", "DuckDuckGo"),
            search_url("DuckDuckGo", "data:text/html,hi")
        );
        assert_eq!(
            normalize_address("mailto:user@example.com", "DuckDuckGo"),
            search_url("DuckDuckGo", "mailto:user@example.com")
        );

        assert_eq!(
            normalize_address("https://example.com/a b", "DuckDuckGo"),
            "https://example.com/a b"
        );
        assert_eq!(
            normalize_address("about:blank", "DuckDuckGo"),
            "about:blank"
        );
        assert_eq!(
            normalize_address("file:///tmp/test.txt", "DuckDuckGo"),
            "file:///tmp/test.txt"
        );
        assert_eq!(
            normalize_address("fenovia://newtab", "DuckDuckGo"),
            "fenovia://newtab"
        );
    }

    #[test]
    fn search_engines_cycle_and_build_urls() {
        assert_eq!(SEARCH_ENGINES.len(), 5);
        assert_eq!(search_engine_label("google"), "Google");
        assert_eq!(search_engine_label("unknown"), "DuckDuckGo");
        assert_eq!(next_search_engine("DuckDuckGo"), "Google");
        assert_eq!(next_search_engine("Google"), "Bing");
        assert_eq!(next_search_engine("Bing"), "Brave");
        assert_eq!(next_search_engine("Brave"), "Startpage");
        assert_eq!(next_search_engine("Startpage"), "DuckDuckGo");
        assert_eq!(next_search_engine("unknown"), "DuckDuckGo");

        assert_eq!(
            search_url("DuckDuckGo", "rust"),
            "https://duckduckgo.com/?q=rust"
        );
        assert_eq!(
            search_url("Google", "rust"),
            "https://www.google.com/search?q=rust"
        );
        assert_eq!(
            search_url("Bing", "rust"),
            "https://www.bing.com/search?q=rust"
        );
        assert_eq!(
            search_url("Brave", "rust"),
            "https://search.brave.com/search?q=rust"
        );
        assert_eq!(
            search_url("Startpage", "rust"),
            "https://www.startpage.com/sp/search?query=rust"
        );
        assert_eq!(
            search_url("unknown", "rust"),
            "https://duckduckgo.com/?q=rust"
        );
    }

    #[test]
    fn host_of_strips_www_prefix() {
        assert_eq!(host_of("https://www.example.com/path"), "example.com");
        assert_eq!(host_of("https://example.com"), "example.com");
        assert_eq!(host_of("https://www.com"), "www.com");
        assert_eq!(host_of("not a url"), "not a url");
    }

    #[test]
    fn percent_decode_handles_utf8_and_malformed_sequences() {
        assert_eq!(percent_decode("My%20Report.pdf"), "My Report.pdf");
        assert_eq!(percent_decode("caf%C3%A9.txt"), "café.txt");
        assert_eq!(percent_decode("100%.txt"), "100%.txt");
        assert_eq!(percent_decode("%2E%2E%2Fetc"), "../etc");
    }

    #[test]
    fn download_urls_ignore_query_and_fragment_case_insensitively() {
        assert!(is_download_url("https://example.com/file.ZIP?token=1"));
        assert!(is_download_url("https://example.com/file.tar.gz#frag"));
        assert!(is_download_url("https://example.com/file.PDF#page=2"));
        assert!(is_download_url("https://example.com/audio.flac"));
        assert!(!is_download_url("https://example.com/page?file=image.zip"));
        assert!(!is_download_url("https://example.com/module.wasm"));
        assert!(!is_download_url("https://example.zip"));
        assert!(!is_download_url("https://example.zip/"));
        assert!(!is_download_url("https://example.com/.zip"));
        assert!(is_download_url("https://example.com/file.zip"));
    }

    #[test]
    fn sanitize_filename_neutralizes_paths_and_long_names() {
        let traversal = sanitize_filename("../../etc/passwd");
        assert!(!traversal.contains('/'));
        assert!(!traversal.contains('\\'));
        assert!(!traversal.starts_with('.'));
        assert!(!traversal.is_empty());

        assert_eq!(sanitize_filename(""), "download");
        assert_eq!(sanitize_filename("..."), "download");
        assert_eq!(sanitize_filename(".bashrc"), "bashrc");
        assert_eq!(sanitize_filename("a/b:c*d?e"), "a_b_c_d_e");

        let long_with_ext = format!("{}.txt", "a".repeat(200));
        let cleaned = sanitize_filename(&long_with_ext);
        assert!(cleaned.chars().count() <= 120);
        assert!(cleaned.ends_with(".txt"));
        assert_eq!(cleaned, format!("{}.txt", "a".repeat(100)));

        let long_unicode = "é".repeat(200);
        let cleaned_unicode = sanitize_filename(&long_unicode);
        assert_eq!(cleaned_unicode.chars().count(), 120);
    }

    #[test]
    fn sanitize_filename_escapes_windows_reserved_names() {
        assert_eq!(sanitize_filename("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_filename("con"), "_con");
        assert_eq!(sanitize_filename("com1.log"), "_com1.log");
        assert_eq!(sanitize_filename("LPT9"), "_LPT9");
        assert_eq!(sanitize_filename("console.txt"), "console.txt");
        assert_eq!(sanitize_filename("com0.txt"), "com0.txt");
    }

    #[test]
    fn secure_navigation_target_upgrades_remote_http_requests() {
        let downgraded = std::collections::HashSet::new();

        let target = secure_navigation_target(
            &Url::parse("http://example.com/path?q=1#f").unwrap(),
            true,
            &downgraded,
        );
        assert!(target.upgraded);
        assert_eq!(target.url.as_str(), "https://example.com/path?q=1#f");

        let target = secure_navigation_target(
            &Url::parse("http://example.com:80/a").unwrap(),
            true,
            &downgraded,
        );
        assert!(target.upgraded);
        assert_eq!(target.url.as_str(), "https://example.com/a");
        assert_eq!(target.url.port(), None);

        let target = secure_navigation_target(
            &Url::parse("http://example.com:8080/a").unwrap(),
            true,
            &downgraded,
        );
        assert!(target.upgraded);
        assert_eq!(target.url.port(), Some(8080));
        assert_eq!(target.url.as_str(), "https://example.com:8080/a");
    }

    #[test]
    fn secure_navigation_target_leaves_non_http_schemes_unchanged() {
        let downgraded = std::collections::HashSet::new();
        for raw in [
            "https://example.com/",
            "fenovia://history",
            "file:///tmp/x",
            "mailto:a@b",
            "about:blank",
        ] {
            let input = Url::parse(raw).unwrap();
            let target = secure_navigation_target(&input, true, &downgraded);
            assert_eq!(target.url, input);
            assert!(!target.upgraded);
        }

        let https = Url::parse("https://example.com:443/a").unwrap();
        let target = secure_navigation_target(&https, true, &downgraded);
        assert_eq!(target.url, https);
        assert!(!target.upgraded);
    }

    #[test]
    fn secure_navigation_target_respects_shield_flag() {
        let downgraded = std::collections::HashSet::new();
        let input = Url::parse("http://example.com/").unwrap();
        let target = secure_navigation_target(&input, false, &downgraded);
        assert_eq!(target.url, input);
        assert!(!target.upgraded);
    }

    #[test]
    fn secure_navigation_target_excludes_local_hosts() {
        let downgraded = std::collections::HashSet::new();
        for raw in [
            "http://localhost/",
            "http://127.0.0.1/",
            "http://10.0.0.2/",
            "http://192.168.1.5/",
            "http://172.16.0.1/",
            "http://[::1]/",
            "http://router.local/",
            "http://x.localhost/",
        ] {
            let input = Url::parse(raw).unwrap();
            let target = secure_navigation_target(&input, true, &downgraded);
            assert_eq!(target.url, input, "should stay http: {raw}");
            assert!(!target.upgraded, "should not upgrade: {raw}");
        }
    }

    #[test]
    fn secure_navigation_target_respects_downgraded_hosts() {
        let mut downgraded = std::collections::HashSet::new();
        downgraded.insert(navigation_host_key("Example.COM."));

        let input = Url::parse("http://example.com/x").unwrap();
        let target = secure_navigation_target(&input, true, &downgraded);
        assert_eq!(target.url, input);
        assert!(!target.upgraded);

        let other = Url::parse("http://other.example/x").unwrap();
        let target = secure_navigation_target(&other, true, &downgraded);
        assert_eq!(target.url.as_str(), "https://other.example/x");
        assert!(target.upgraded);
    }

    #[test]
    fn navigation_host_key_trims_dots_and_lowercases() {
        assert_eq!(navigation_host_key("  Example.COM.  "), "example.com");
        assert_eq!(navigation_host_key("Example.COM..."), "example.com");
        assert_eq!(navigation_host_key("example.com"), "example.com");
        assert_eq!(navigation_host_key(""), "");
    }

    #[test]
    fn unique_path_avoids_existing_files() {
        let unique = format!(
            "fenovia-url-util-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let dir = std::env::temp_dir().join(unique);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let existing = dir.join("a.txt");
        std::fs::write(&existing, b"x").expect("write existing file");

        let picked = unique_path(&dir, "a.txt");
        assert_eq!(picked, dir.join("a (1).txt"));
        assert!(!picked.exists());

        std::fs::write(&picked, b"y").expect("write picked file");
        assert_eq!(unique_path(&dir, "a.txt"), dir.join("a (2).txt"));
        assert_eq!(unique_path(&dir, "noext"), dir.join("noext"));

        std::fs::remove_dir_all(&dir).expect("clean temp dir");
    }
}
