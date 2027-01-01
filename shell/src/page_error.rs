//! Pure error-page model shared by the Fenovia shell.

/// Category of page failure shown by the error page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Load,
    Certificate,
    HttpsFallbackFailed,
    Crash,
}

/// Data needed to render and retry a failed page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageError {
    pub url: String,
    pub retry_url: String,
    pub kind: ErrorKind,
    pub detail: Option<String>,
    http_fallback: Option<String>,
}

impl PageError {
    pub fn load(url: impl Into<String>, retry_url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            retry_url: retry_url.into(),
            kind: ErrorKind::Load,
            detail: None,
            http_fallback: None,
        }
    }

    pub fn certificate(url: impl Into<String>, retry_url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            retry_url: retry_url.into(),
            kind: ErrorKind::Certificate,
            detail: None,
            http_fallback: None,
        }
    }

    pub fn https_fallback_failed(url: impl Into<String>, retry_url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            retry_url: retry_url.into(),
            kind: ErrorKind::HttpsFallbackFailed,
            detail: None,
            http_fallback: None,
        }
    }

    pub fn crash(url: impl Into<String>, retry_url: impl Into<String>, reason: &str) -> Self {
        Self {
            url: url.into(),
            retry_url: retry_url.into(),
            kind: ErrorKind::Crash,
            detail: sanitize_detail(reason),
            http_fallback: None,
        }
    }

    /// Maps Servo's built-in error document titles to a `PageError`.
    pub fn from_servo_error_title(
        title: &str,
        url: impl Into<String>,
        retry_url: impl Into<String>,
    ) -> Option<Self> {
        match title.trim() {
            "Error loading page" => Some(Self::load(url, retry_url)),
            "Certificate error" => Some(Self::certificate(url, retry_url)),
            _ => None,
        }
    }

    /// Attach a one-time HTTP option to a failed HTTPS upgrade. Certificate
    /// errors must never offer a downgrade. The caller also validates the
    /// parsed URL and its origin before offering the option.
    pub fn with_http_fallback(mut self, original: &str) -> Self {
        if self.kind == ErrorKind::Load && original.starts_with("http://") {
            self.http_fallback = Some(original.to_owned());
            // Retry goes through HTTPS-first again, not straight to HTTP.
            self.retry_url = original.to_owned();
        }
        self
    }

    pub fn http_fallback(&self) -> Option<&str> {
        self.http_fallback.as_deref()
    }

    pub fn heading(&self) -> &'static str {
        match self.kind {
            ErrorKind::Load | ErrorKind::Certificate | ErrorKind::HttpsFallbackFailed => {
                "This page couldn't be loaded"
            }
            ErrorKind::Crash => "Page crashed",
        }
    }

    pub fn message(&self) -> String {
        match self.kind {
            ErrorKind::Load if self.http_fallback().is_some() => {
                "The secure connection could not be established. You can retry securely or open this address once over unencrypted HTTP. Do not enter passwords or other sensitive information.".to_string()
            }
            ErrorKind::Load => {
                "The page could not be loaded. Check the address and your connection.".to_string()
            }
            ErrorKind::Certificate => "The secure connection could not be established.".to_string(),
            ErrorKind::HttpsFallbackFailed => {
                "The secure connection failed and the HTTP fallback also failed.".to_string()
            }
            ErrorKind::Crash => {
                let base = "The page crashed while rendering.";
                match &self.detail {
                    Some(detail) if !detail.is_empty() => format!("{base} {detail}"),
                    _ => base.to_string(),
                }
            }
        }
    }

    pub fn action_label(&self) -> &'static str {
        match self.kind {
            ErrorKind::Load | ErrorKind::Certificate | ErrorKind::HttpsFallbackFailed => "Retry",
            ErrorKind::Crash => "Reload",
        }
    }
}

fn sanitize_detail(reason: &str) -> Option<String> {
    let collapsed: String = reason
        .chars()
        .map(|ch| if ch.is_ascii_control() { ' ' } else { ch })
        .collect();
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut capped: String = trimmed.chars().take(160).collect();
    if trimmed.chars().count() > 160 {
        capped.push('…');
    }
    Some(capped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servo_error_titles_are_matched_exactly() {
        let load = PageError::from_servo_error_title(
            "Error loading page",
            "http://example.com/",
            "https://example.com/",
        )
        .expect("load title");
        assert_eq!(load.kind, ErrorKind::Load);
        assert_eq!(load.url, "http://example.com/");
        assert_eq!(load.retry_url, "https://example.com/");

        let cert = PageError::from_servo_error_title(
            "  Certificate error \n",
            "https://example.com/",
            "https://example.com/",
        )
        .expect("certificate title");
        assert_eq!(cert.kind, ErrorKind::Certificate);

        assert!(PageError::from_servo_error_title(
            "Example Domain",
            "https://example.com/",
            "https://example.com/"
        )
        .is_none());
        assert!(PageError::from_servo_error_title(
            "Error loading page!",
            "https://example.com/",
            "https://example.com/"
        )
        .is_none());
        assert!(PageError::from_servo_error_title(
            "certificate error",
            "https://example.com/",
            "https://example.com/"
        )
        .is_none());
    }

    #[test]
    fn constructors_set_kind_and_preserve_urls() {
        let load = PageError::load("http://example.com/a?x=1", "https://example.com/a?x=1");
        assert_eq!(load.kind, ErrorKind::Load);
        assert_eq!(load.url, "http://example.com/a?x=1");
        assert_eq!(load.retry_url, "https://example.com/a?x=1");
        assert_eq!(load.detail, None);

        let cert = PageError::certificate("https://expired.example/", "https://expired.example/");
        assert_eq!(cert.kind, ErrorKind::Certificate);
        assert_eq!(cert.url, "https://expired.example/");
        assert_eq!(cert.retry_url, "https://expired.example/");

        let fallback =
            PageError::https_fallback_failed("http://example.com/", "http://example.com/");
        assert_eq!(fallback.kind, ErrorKind::HttpsFallbackFailed);
        assert_eq!(fallback.url, "http://example.com/");
        assert_eq!(fallback.retry_url, "http://example.com/");

        let crash = PageError::crash("fenovia://tab", "https://example.com/", "panic");
        assert_eq!(crash.kind, ErrorKind::Crash);
        assert_eq!(crash.url, "fenovia://tab");
        assert_eq!(crash.retry_url, "https://example.com/");
        assert_eq!(crash.detail.as_deref(), Some("panic"));
    }

    #[test]
    fn headings_messages_and_actions_match_each_kind() {
        let load = PageError::load("https://a.test/", "https://a.test/");
        assert_eq!(load.heading(), "This page couldn't be loaded");
        assert_eq!(
            load.message(),
            "The page could not be loaded. Check the address and your connection."
        );
        assert_eq!(load.action_label(), "Retry");

        let cert = PageError::certificate("https://a.test/", "https://a.test/");
        assert_eq!(cert.heading(), "This page couldn't be loaded");
        assert_eq!(
            cert.message(),
            "The secure connection could not be established."
        );
        assert_eq!(cert.action_label(), "Retry");

        let fallback = PageError::https_fallback_failed("http://a.test/", "http://a.test/");
        assert_eq!(fallback.heading(), "This page couldn't be loaded");
        assert_eq!(
            fallback.message(),
            "The secure connection failed and the HTTP fallback also failed."
        );
        assert_eq!(fallback.action_label(), "Retry");

        let crash = PageError::crash("https://a.test/", "https://a.test/", "");
        assert_eq!(crash.heading(), "Page crashed");
        assert_eq!(crash.message(), "The page crashed while rendering.");
        assert_eq!(crash.action_label(), "Reload");
    }

    #[test]
    fn crash_detail_is_sanitized_and_truncated() {
        let cleaned = PageError::crash(
            "https://a.test/",
            "https://a.test/",
            "  line1\nline2\tline3\u{0007}  ",
        );
        assert_eq!(cleaned.detail.as_deref(), Some("line1 line2 line3"));
        assert_eq!(
            cleaned.message(),
            "The page crashed while rendering. line1 line2 line3"
        );

        let long = "é".repeat(200);
        let capped = PageError::crash("https://a.test/", "https://a.test/", &long);
        let detail = capped.detail.expect("detail");
        assert_eq!(detail.chars().count(), 161);
        assert!(detail.ends_with('…'));
        assert_eq!(detail.chars().take(160).count(), 160);

        let exact = "a".repeat(160);
        let uncapped = PageError::crash("https://a.test/", "https://a.test/", &exact);
        assert_eq!(uncapped.detail.as_deref(), Some(exact.as_str()));

        let empty = PageError::crash("https://a.test/", "https://a.test/", " \n\t\u{0000} ");
        assert_eq!(empty.detail, None);
        assert_eq!(empty.message(), "The page crashed while rendering.");
    }

    #[test]
    fn only_network_load_errors_offer_explicit_http_fallback() {
        let https = "https://example.com/path";
        let http = "http://example.com/path";
        let error = PageError::load(https, https).with_http_fallback(http);
        assert_eq!(error.http_fallback(), Some(http));
        assert_eq!(error.retry_url, http);
        assert!(error.message().contains("unencrypted HTTP"));
        assert_eq!(
            PageError::certificate(https, https)
                .with_http_fallback(http)
                .http_fallback(),
            None
        );
        assert_eq!(
            PageError::https_fallback_failed(http, http)
                .with_http_fallback(http)
                .http_fallback(),
            None
        );
        assert_eq!(
            PageError::load(https, https)
                .with_http_fallback("file:///etc/passwd")
                .http_fallback(),
            None
        );
    }

    #[test]
    fn retry_url_stays_distinct_from_display_url() {
        let error = PageError::https_fallback_failed(
            "https://example.com/path?q=1",
            "http://example.com/path?q=1",
        );
        assert_eq!(error.url, "https://example.com/path?q=1");
        assert_eq!(error.retry_url, "http://example.com/path?q=1");
        assert_ne!(error.url, error.retry_url);
    }
}
