use std::path::Path;

use url::Url;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResourceType {
    Document,
    Subdocument,
    Script,
    Stylesheet,
    Image,
    Font,
    XmlHttpRequest,
    WebSocket,
    Media,
    Ping,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct RequestInfo<'a> {
    pub url: &'a Url,
    pub document_host: Option<&'a str>,
    pub resource_type: ResourceType,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListStats {
    pub blocks: usize,
    pub exceptions: usize,
    pub user_blocks: usize,
    pub user_exceptions: usize,
    pub skipped: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Anchor {
    Domain,
    Start,
    Any,
}

enum Token {
    Literal(u8),
    Star,
    Separator,
}

struct Pattern {
    anchor: Anchor,
    tokens: Vec<Token>,
}

#[derive(Default)]
struct RuleOptions {
    types_include: Vec<ResourceType>,
    types_exclude: Vec<ResourceType>,
    require_third_party: Option<bool>,
    party_conflict: bool,
    domain_include: Vec<String>,
    domain_exclude: Vec<String>,
}

struct Rule {
    raw: String,
    pattern: Pattern,
    options: RuleOptions,
}

pub struct FilterList {
    rules: Vec<Rule>,
    exceptions: Vec<Rule>,
    stats: ListStats,
}

pub const BUNDLED_RULES: &str = "\
! Fenovia bundled tracker and ad domain rules
||google-analytics.com^
||googletagmanager.com^
||doubleclick.net^
||googlesyndication.com^
||googleadservices.com^
||facebook.net^
||connect.facebook.net^
||analytics.twitter.com^
||ads-twitter.com^
||hotjar.com^
||clarity.ms^
||mixpanel.com^
||segment.io^
||segment.com^
||amplitude.com^
||fullstory.com^
||mouseflow.com^
||crazyegg.com^
||optimizely.com^
||quantserve.com^
||scorecardresearch.com^
||adnxs.com^
||criteo.com^
||taboola.com^
||outbrain.com^
||amazon-adsystem.com^
||adsrvr.org^
||pubmatic.com^
||rubiconproject.com^
||openx.net^
||smartadserver.com^
||teads.tv^
||yieldmo.com^
||matomo.cloud^
||plausible.io^
||newrelic.com^
||nr-data.net^
||sentry.io^
||bugsnag.com^
||logrocket.com^
||heap.io^
||kissmetrics.com^
||ads.pinterest.com^
||analytics.tiktok.com^
||snap.licdn.com^
||px.ads.linkedin.com^
||static.ads-twitter.com^
||analytics.yahoo.com^
||ads.yahoo.com^
||mc.yandex.ru^
||metrika.yandex.ru^
||cloudflareinsights.com^
||cdn.mxpnl.com^
||js.hs-scripts.com^
||hs-analytics.net^
||ads.linkedin.com^
||adform.net^
||adsafeprotected.com^
||bat.bing.com^
||ct.pinterest.com^
||tr.snapchat.com^
||cdn.branch.io^
||adroll.com^
||demdex.net^
||everesttech.net^
||flashtalking.com^
||moatads.com^
||contextweb.com^
||casalemedia.com^
||bidswitch.net^
||sharethrough.com^
||spotxchange.com^
||tremorhub.com^
||turn.com^
||simpli.fi^
||exelator.com^
||mathtag.com^
||crwdcntrl.net^
||2mdn.net^
||posthog.com^
||datadoghq.com^
||intercom.io^
||intercomcdn.com^
||drift.com^
||driftcdn.com^
||marketo.net^
||mktoresp.com^
||hs-scripts.com^
||hsleadflows.net^
||hscollectedforms.net^
";

impl FilterList {
    pub fn bundled() -> Self {
        Self::from_texts(BUNDLED_RULES, None)
    }

    pub fn load_user_file(path: &Path) -> Self {
        let mut list = Self::from_texts(BUNDLED_RULES, None);
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let skipped_before = list.stats.skipped;
                list.parse_into(&text, true);
                let user_skipped = list.stats.skipped.saturating_sub(skipped_before);
                if user_skipped > 0 {
                    eprintln!(
                        "[fenovia] filters: skipped {} unsupported or invalid rule(s) in {}",
                        user_skipped,
                        path.display()
                    );
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                eprintln!(
                    "[fenovia] filters: could not read {}: {}",
                    path.display(),
                    error
                );
            }
        }
        list
    }

    pub fn from_texts(bundled: &str, user: Option<&str>) -> Self {
        let mut list = Self {
            rules: Vec::new(),
            exceptions: Vec::new(),
            stats: ListStats::default(),
        };
        list.parse_into(bundled, false);
        if let Some(user) = user {
            list.parse_into(user, true);
        }
        list
    }

    pub fn evaluate(&self, request: &RequestInfo<'_>) -> Option<&str> {
        let canonical = canonical_url(request.url);
        let candidates = host_candidates(&canonical);
        for rule in &self.exceptions {
            if rule_matches(rule, request, &canonical, &candidates) {
                return None;
            }
        }
        for rule in &self.rules {
            if rule_matches(rule, request, &canonical, &candidates) {
                return Some(rule.raw.as_str());
            }
        }
        None
    }

    pub fn stats(&self) -> ListStats {
        self.stats
    }

    fn parse_into(&mut self, text: &str, is_user: bool) {
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('!') || line.starts_with('#') {
                continue;
            }
            if is_unsupported_rule(line) {
                self.stats.skipped += 1;
                continue;
            }
            let mut tokens = line.split_whitespace();
            if let Some(first) = tokens.next() {
                if matches!(first, "0.0.0.0" | "127.0.0.1" | "::") {
                    let parsed = match tokens.next() {
                        Some(domain) if valid_hosts_domain(domain) => {
                            compile_rule(&format!("||{}^", domain.to_ascii_lowercase()))
                        }
                        _ => None,
                    };
                    self.record(parsed, is_user);
                    continue;
                }
            }
            self.record(compile_rule(line), is_user);
        }
    }

    fn record(&mut self, parsed: Option<(bool, Rule)>, is_user: bool) {
        match parsed {
            Some((true, rule)) => {
                self.exceptions.push(rule);
                self.stats.exceptions += 1;
                if is_user {
                    self.stats.user_exceptions += 1;
                }
            }
            Some((false, rule)) => {
                self.rules.push(rule);
                self.stats.blocks += 1;
                if is_user {
                    self.stats.user_blocks += 1;
                }
            }
            None => self.stats.skipped += 1,
        }
    }
}

fn is_unsupported_rule(line: &str) -> bool {
    const COSMETIC_MARKERS: &[&str] = &["##", "#@#", "#?#", "#$#", "#%#"];
    if COSMETIC_MARKERS.iter().any(|marker| line.contains(marker)) {
        return true;
    }
    line.starts_with('/') && line.len() > 1 && line[1..].contains('/')
}

fn valid_hosts_domain(domain: &str) -> bool {
    if domain.is_empty() || !domain.is_ascii() {
        return false;
    }
    domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

fn compile_rule(line: &str) -> Option<(bool, Rule)> {
    let (exception, body) = match line.strip_prefix("@@") {
        Some(rest) => (true, rest),
        None => (false, line),
    };
    let (pattern_text, options_text) = match body.rfind('$') {
        Some(index) => (&body[..index], Some(&body[index + 1..])),
        None => (body, None),
    };
    let options = match options_text {
        Some(text) => parse_options(text)?,
        None => RuleOptions::default(),
    };
    let pattern = compile_pattern(pattern_text)?;
    Some((
        exception,
        Rule {
            raw: line.to_string(),
            pattern,
            options,
        },
    ))
}

fn compile_pattern(text: &str) -> Option<Pattern> {
    if text.is_empty() {
        return None;
    }
    let (anchor, rest) = if let Some(rest) = text.strip_prefix("||") {
        (Anchor::Domain, rest)
    } else if let Some(rest) = text.strip_prefix('|') {
        (Anchor::Start, rest)
    } else {
        (Anchor::Any, text)
    };
    let (rest, end_anchor) = match rest.strip_suffix('|') {
        Some(rest) => (rest, true),
        None => (rest, false),
    };
    if rest.is_empty() {
        return None;
    }
    let mut tokens = Vec::new();
    for byte in rest.bytes() {
        match byte {
            b'*' => tokens.push(Token::Star),
            b'^' => tokens.push(Token::Separator),
            other => tokens.push(Token::Literal(other.to_ascii_lowercase())),
        }
    }
    if !end_anchor {
        tokens.push(Token::Star);
    }
    Some(Pattern { anchor, tokens })
}

fn parse_options(text: &str) -> Option<RuleOptions> {
    if text.is_empty() {
        return None;
    }
    let mut options = RuleOptions::default();
    for raw in text.split(',') {
        if raw.is_empty() {
            return None;
        }
        let option = raw.to_ascii_lowercase();
        match option.as_str() {
            "third-party" | "3p" => set_party_requirement(&mut options, true),
            "~third-party" | "~3p" | "first-party" | "1p" => {
                set_party_requirement(&mut options, false)
            }
            "~first-party" | "~1p" => set_party_requirement(&mut options, true),
            _ => {
                if let Some(value) = option.strip_prefix("domain=") {
                    if !parse_domain_option(value, &mut options) {
                        return None;
                    }
                } else if let Some(name) = option.strip_prefix('~') {
                    let resource_type = parse_resource_type(name)?;
                    options.types_exclude.push(resource_type);
                } else if let Some(resource_type) = parse_resource_type(&option) {
                    options.types_include.push(resource_type);
                } else {
                    return None;
                }
            }
        }
    }
    Some(options)
}

fn set_party_requirement(options: &mut RuleOptions, third_party: bool) {
    match options.require_third_party {
        None => options.require_third_party = Some(third_party),
        Some(existing) if existing != third_party => options.party_conflict = true,
        _ => {}
    }
}

fn parse_resource_type(name: &str) -> Option<ResourceType> {
    match name {
        "document" => Some(ResourceType::Document),
        "subdocument" | "frame" => Some(ResourceType::Subdocument),
        "script" => Some(ResourceType::Script),
        "stylesheet" | "css" => Some(ResourceType::Stylesheet),
        "image" => Some(ResourceType::Image),
        "font" => Some(ResourceType::Font),
        "xmlhttprequest" | "xhr" => Some(ResourceType::XmlHttpRequest),
        "websocket" => Some(ResourceType::WebSocket),
        "media" => Some(ResourceType::Media),
        "ping" => Some(ResourceType::Ping),
        "other" => Some(ResourceType::Other),
        _ => None,
    }
}

fn parse_domain_option(value: &str, options: &mut RuleOptions) -> bool {
    if value.is_empty() {
        return false;
    }
    for raw_entry in value.split('|') {
        if raw_entry.is_empty()
            || raw_entry
                .chars()
                .any(|ch| ch.is_whitespace() || matches!(ch, '/' | '*' | '^'))
        {
            return false;
        }
        let (negative, host_text) = match raw_entry.strip_prefix('~') {
            Some(rest) => (true, rest),
            None => (false, raw_entry),
        };
        if host_text.is_empty() {
            return false;
        }
        let host = host_text.trim_end_matches('.');
        if host.is_empty() {
            return false;
        }
        let host = host.to_ascii_lowercase();
        if negative {
            options.domain_exclude.push(host);
        } else {
            options.domain_include.push(host);
        }
    }
    true
}

fn canonical_url(url: &Url) -> String {
    let full = url.as_str();
    let without_fragment = match full.find('#') {
        Some(index) => &full[..index],
        None => full,
    };
    without_fragment.to_ascii_lowercase()
}

fn host_candidates(canonical: &str) -> Vec<usize> {
    let scheme_end = match canonical.find("://") {
        Some(index) => index + 3,
        None => return Vec::new(),
    };
    let after_scheme = &canonical[scheme_end..];
    let authority_end = after_scheme
        .find(|ch| matches!(ch, '/' | '?' | '#' | '\\'))
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    if authority.is_empty() {
        return Vec::new();
    }
    let host_offset = match authority.rfind('@') {
        Some(index) => index + 1,
        None => 0,
    };
    let host_part = &authority[host_offset..];
    let host_len = if host_part.starts_with('[') {
        match host_part.find(']') {
            Some(index) => index + 1,
            None => host_part.len(),
        }
    } else {
        match host_part.find(':') {
            Some(index) => index,
            None => host_part.len(),
        }
    };
    if host_len == 0 {
        return Vec::new();
    }
    let hostname = &host_part[..host_len];
    let host_start = scheme_end + host_offset;
    let mut candidates = vec![host_start];
    for (index, byte) in hostname.bytes().enumerate() {
        if byte == b'.' && index + 1 < hostname.len() {
            candidates.push(host_start + index + 1);
        }
    }
    candidates
}

fn is_separator_allowed(byte: u8) -> bool {
    matches!(
        byte,
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.' | b'%'
    )
}

fn build_dp(tokens: &[Token], text: &[u8]) -> Vec<Vec<bool>> {
    let token_count = tokens.len();
    let text_len = text.len();
    let mut dp = vec![vec![false; text_len + 1]; token_count + 1];
    dp[token_count][text_len] = true;
    for token_index in (0..token_count).rev() {
        match tokens[token_index] {
            Token::Star => {
                for position in (0..=text_len).rev() {
                    dp[token_index][position] = dp[token_index + 1][position]
                        || (position < text_len && dp[token_index][position + 1]);
                }
            }
            Token::Separator => {
                for position in 0..text_len {
                    dp[token_index][position] = if is_separator_allowed(text[position]) {
                        false
                    } else {
                        dp[token_index + 1][position + 1]
                    };
                }
                dp[token_index][text_len] = dp[token_index + 1][text_len];
            }
            Token::Literal(byte) => {
                for position in 0..text_len {
                    dp[token_index][position] =
                        text[position] == byte && dp[token_index + 1][position + 1];
                }
                dp[token_index][text_len] = false;
            }
        }
    }
    dp
}

fn rule_matches(
    rule: &Rule,
    request: &RequestInfo<'_>,
    canonical: &str,
    candidates: &[usize],
) -> bool {
    if !options_match(&rule.options, request) {
        return false;
    }
    let text = canonical.as_bytes();
    let dp = build_dp(&rule.pattern.tokens, text);
    match rule.pattern.anchor {
        Anchor::Domain => candidates
            .iter()
            .any(|&position| position <= text.len() && dp[0][position]),
        Anchor::Start => dp[0][0],
        Anchor::Any => (0..=text.len()).any(|position| dp[0][position]),
    }
}

fn options_match(options: &RuleOptions, request: &RequestInfo<'_>) -> bool {
    if options.party_conflict {
        return false;
    }
    if let Some(require_third_party) = options.require_third_party {
        let third_party = !is_first_party(request);
        if third_party != require_third_party {
            return false;
        }
    }
    let resource_type = request.resource_type;
    if options.types_exclude.contains(&resource_type) {
        return false;
    }
    if !options.types_include.is_empty() && !options.types_include.contains(&resource_type) {
        return false;
    }
    domain_option_matches(options, request)
}

fn normalize_host(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

fn parse_ip_host(host: &str) -> Option<std::net::IpAddr> {
    let trimmed = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    trimmed.parse::<std::net::IpAddr>().ok()
}

fn is_first_party(request: &RequestInfo<'_>) -> bool {
    let Some(document_host) = request.document_host else {
        return true;
    };
    let Some(request_host) = request.url.host_str() else {
        return false;
    };
    let document = normalize_host(document_host);
    let host = normalize_host(request_host);
    if document.is_empty() || host.is_empty() {
        return false;
    }
    let document_ip = parse_ip_host(&document);
    let host_ip = parse_ip_host(&host);
    if document_ip.is_some() || host_ip.is_some() {
        return match (document_ip, host_ip) {
            (Some(left), Some(right)) => left == right,
            _ => false,
        };
    }
    host == document
        || host.ends_with(&format!(".{document}"))
        || document.ends_with(&format!(".{host}"))
}

fn domain_option_matches(options: &RuleOptions, request: &RequestInfo<'_>) -> bool {
    if options.domain_include.is_empty() && options.domain_exclude.is_empty() {
        return true;
    }
    let Some(document_host) = request.document_host else {
        return options.domain_include.is_empty();
    };
    let document = normalize_host(document_host);
    if document.is_empty() {
        return options.domain_include.is_empty();
    }
    let matches_entry = |entry: &str| document == entry || document.ends_with(&format!(".{entry}"));
    if options
        .domain_exclude
        .iter()
        .any(|entry| matches_entry(entry))
    {
        return false;
    }
    if options.domain_include.is_empty() {
        true
    } else {
        options
            .domain_include
            .iter()
            .any(|entry| matches_entry(entry))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(name: &str) -> Self {
            let counter = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
            let mut path = std::env::temp_dir();
            path.push(format!(
                "fenovia_filters_test_{}_{}_{}",
                name,
                std::process::id(),
                counter
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &std::path::Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    const ALL_TYPES: [ResourceType; 11] = [
        ResourceType::Document,
        ResourceType::Subdocument,
        ResourceType::Script,
        ResourceType::Stylesheet,
        ResourceType::Image,
        ResourceType::Font,
        ResourceType::XmlHttpRequest,
        ResourceType::WebSocket,
        ResourceType::Media,
        ResourceType::Ping,
        ResourceType::Other,
    ];

    const OLD_TRACKER_HOSTS: &[&str] = &[
        "google-analytics.com",
        "googletagmanager.com",
        "doubleclick.net",
        "googlesyndication.com",
        "googleadservices.com",
        "facebook.net",
        "connect.facebook.net",
        "analytics.twitter.com",
        "ads-twitter.com",
        "hotjar.com",
        "clarity.ms",
        "mixpanel.com",
        "segment.io",
        "segment.com",
        "amplitude.com",
        "fullstory.com",
        "mouseflow.com",
        "crazyegg.com",
        "optimizely.com",
        "quantserve.com",
        "scorecardresearch.com",
        "adnxs.com",
        "criteo.com",
        "taboola.com",
        "outbrain.com",
        "amazon-adsystem.com",
        "adsrvr.org",
        "pubmatic.com",
        "rubiconproject.com",
        "openx.net",
        "smartadserver.com",
        "teads.tv",
        "yieldmo.com",
        "matomo.cloud",
        "plausible.io",
        "newrelic.com",
        "nr-data.net",
        "sentry.io",
        "bugsnag.com",
        "logrocket.com",
        "heap.io",
        "kissmetrics.com",
        "ads.pinterest.com",
        "analytics.tiktok.com",
        "snap.licdn.com",
        "px.ads.linkedin.com",
        "static.ads-twitter.com",
        "analytics.yahoo.com",
        "ads.yahoo.com",
        "mc.yandex.ru",
        "metrika.yandex.ru",
        "cloudflareinsights.com",
        "cdn.mxpnl.com",
        "js.hs-scripts.com",
        "hs-analytics.net",
        "ads.linkedin.com",
    ];

    fn evaluate_owned(
        list: &FilterList,
        url_text: &str,
        document_host: Option<&str>,
        resource_type: ResourceType,
    ) -> Option<String> {
        let url = Url::parse(url_text).unwrap();
        let request = RequestInfo {
            url: &url,
            document_host,
            resource_type,
        };
        list.evaluate(&request).map(str::to_string)
    }

    fn blocked(list: &FilterList, url_text: &str) -> bool {
        evaluate_owned(list, url_text, None, ResourceType::Other).is_some()
    }

    #[test]
    fn parser_skips_comments_blank_and_converts_hosts() {
        let user = "\n! comment\n# another comment\n  \n0.0.0.0 adform.net\n127.0.0.1 tracker.example\n:: ipv6.example\n0.0.0.0 bad_domain.com\n0.0.0.0\n";
        let list = FilterList::from_texts("", Some(user));
        let stats = list.stats();
        assert_eq!(stats.blocks, 3);
        assert_eq!(stats.user_blocks, 3);
        assert_eq!(stats.skipped, 2);
        assert_eq!(
            evaluate_owned(
                &list,
                "https://sub.adform.net/pixel.js",
                Some("page.test"),
                ResourceType::Script
            ),
            Some("||adform.net^".to_string())
        );
        assert_eq!(
            evaluate_owned(
                &list,
                "https://tracker.example/x",
                Some("page.test"),
                ResourceType::Image
            ),
            Some("||tracker.example^".to_string())
        );
        assert!(blocked(&list, "https://ipv6.example/x"));
        assert!(!blocked(&list, "https://bad_domain.com/x"));
    }

    #[test]
    fn domain_anchor_exact_subdomain_port_and_spoof_rejection() {
        let list = FilterList::from_texts("||example.com^\n", None);
        assert_eq!(
            evaluate_owned(&list, "https://example.com/", None, ResourceType::Other),
            Some("||example.com^".to_string())
        );
        assert!(blocked(&list, "https://sub.example.com/a"));
        assert!(blocked(&list, "https://deep.sub.example.com/a"));
        assert!(blocked(&list, "http://example.com:8080/path"));
        assert!(blocked(&list, "https://user:pass@sub.example.com/path?q=1"));
        assert!(!blocked(&list, "https://notexample.com/"));
        assert!(!blocked(&list, "https://example.com.evil.com/"));
        assert!(!blocked(&list, "https://evil.com/?next=example.com"));
    }

    #[test]
    fn separator_wildcards_anchors_and_case() {
        let list = FilterList::from_texts(
            "||example.com/ads^\n||wild.test/a*b\n|https://start.test/\nend.test/path|\n||case.test/AbC\n",
            None,
        );
        assert!(blocked(&list, "https://example.com/ads"));
        assert!(blocked(&list, "https://example.com/ads?x=1"));
        assert!(blocked(&list, "https://example.com/ads/more"));
        assert!(!blocked(&list, "https://example.com/ads.txt"));
        assert!(!blocked(&list, "https://example.com/adsx"));

        assert!(blocked(&list, "https://wild.test/ab"));
        assert!(blocked(&list, "https://wild.test/a123b"));
        assert!(blocked(&list, "https://wild.test/a/b"));
        assert!(!blocked(&list, "https://wild.test/a123c"));

        assert!(blocked(&list, "https://start.test/page"));
        assert!(!blocked(
            &list,
            "https://other.test/?ref=https://start.test/"
        ));

        assert!(blocked(&list, "https://other.test/end.test/path"));
        assert!(!blocked(&list, "https://other.test/end.test/path/more"));
        assert!(!blocked(&list, "https://other.test/end.test/path?x=1"));

        assert!(blocked(&list, "https://CASE.test/abc/def"));
        assert!(blocked(&list, "HTTPS://Case.Test/ABC"));
    }

    #[test]
    fn resource_type_options_positive_and_negative() {
        let type_cases = [
            ("document", ResourceType::Document),
            ("subdocument", ResourceType::Subdocument),
            ("frame", ResourceType::Subdocument),
            ("script", ResourceType::Script),
            ("stylesheet", ResourceType::Stylesheet),
            ("css", ResourceType::Stylesheet),
            ("image", ResourceType::Image),
            ("font", ResourceType::Font),
            ("xmlhttprequest", ResourceType::XmlHttpRequest),
            ("xhr", ResourceType::XmlHttpRequest),
            ("websocket", ResourceType::WebSocket),
            ("media", ResourceType::Media),
            ("ping", ResourceType::Ping),
            ("other", ResourceType::Other),
        ];
        for (name, resource_type) in type_cases {
            let positive = FilterList::from_texts(&format!("||types.test^${name}\n"), None);
            assert!(
                evaluate_owned(&positive, "https://types.test/x", None, resource_type).is_some(),
                "positive option {name} should match"
            );
            for other in ALL_TYPES {
                if other != resource_type {
                    assert!(
                        evaluate_owned(&positive, "https://types.test/x", None, other).is_none(),
                        "positive option {name} should not match {other:?}"
                    );
                }
            }
            let negative = FilterList::from_texts(&format!("||types.test^$~{name}\n"), None);
            assert!(
                evaluate_owned(&negative, "https://types.test/x", None, resource_type).is_none(),
                "negative option ~{name} should reject {resource_type:?}"
            );
            for other in ALL_TYPES {
                if other != resource_type {
                    assert!(
                        evaluate_owned(&negative, "https://types.test/x", None, other).is_some(),
                        "negative option ~{name} should allow {other:?}"
                    );
                }
            }
        }
        let positive_union = FilterList::from_texts("||types.test^$script,image\n", None);
        assert!(evaluate_owned(
            &positive_union,
            "https://types.test/x",
            None,
            ResourceType::Script
        )
        .is_some());
        assert!(evaluate_owned(
            &positive_union,
            "https://types.test/x",
            None,
            ResourceType::Image
        )
        .is_some());
        assert!(evaluate_owned(
            &positive_union,
            "https://types.test/x",
            None,
            ResourceType::Font
        )
        .is_none());
        let with_negative = FilterList::from_texts("||types.test^$script,~document\n", None);
        assert!(evaluate_owned(
            &with_negative,
            "https://types.test/x",
            None,
            ResourceType::Script
        )
        .is_some());
        assert!(evaluate_owned(
            &with_negative,
            "https://types.test/x",
            None,
            ResourceType::Document
        )
        .is_none());
    }

    #[test]
    fn party_options_third_party_and_first_party() {
        for option in ["third-party", "3p"] {
            let list = FilterList::from_texts(&format!("||party.test^${option}\n"), None);
            assert!(evaluate_owned(
                &list,
                "https://party.test/x",
                Some("page.test"),
                ResourceType::Script
            )
            .is_some());
            assert!(evaluate_owned(
                &list,
                "https://party.test/x",
                Some("sub.example.com"),
                ResourceType::Script
            )
            .is_some());
            assert!(evaluate_owned(
                &list,
                "https://party.test/x",
                Some("party.test"),
                ResourceType::Script
            )
            .is_none());
            assert!(
                evaluate_owned(&list, "https://party.test/x", None, ResourceType::Script).is_none()
            );
        }
        for option in ["~third-party", "~3p", "first-party", "1p"] {
            let list = FilterList::from_texts(&format!("||party.test^${option}\n"), None);
            assert!(evaluate_owned(
                &list,
                "https://party.test/x",
                Some("party.test"),
                ResourceType::Script
            )
            .is_some());
            assert!(evaluate_owned(
                &list,
                "https://party.test/x",
                Some("PARTY.TEST."),
                ResourceType::Script
            )
            .is_some());
            assert!(
                evaluate_owned(&list, "https://party.test/x", None, ResourceType::Script).is_some()
            );
            assert!(evaluate_owned(
                &list,
                "https://party.test/x",
                Some("page.test"),
                ResourceType::Script
            )
            .is_none());
        }
        for option in ["~first-party", "~1p"] {
            let list = FilterList::from_texts(&format!("||party.test^${option}\n"), None);
            assert!(evaluate_owned(
                &list,
                "https://party.test/x",
                Some("page.test"),
                ResourceType::Script
            )
            .is_some());
            assert!(evaluate_owned(
                &list,
                "https://party.test/x",
                Some("party.test"),
                ResourceType::Script
            )
            .is_none());
            assert!(
                evaluate_owned(&list, "https://party.test/x", None, ResourceType::Script).is_none()
            );
        }
    }

    #[test]
    fn party_subdomain_ip_none_and_conflict_cases() {
        let first_party = FilterList::from_texts("||tracker.test^$first-party\n", None);
        assert!(evaluate_owned(
            &first_party,
            "https://a.b.tracker.test/x",
            Some("tracker.test"),
            ResourceType::Script
        )
        .is_some());
        assert!(evaluate_owned(
            &first_party,
            "https://tracker.test/x",
            Some("a.b.tracker.test"),
            ResourceType::Script
        )
        .is_some());
        assert!(evaluate_owned(
            &first_party,
            "https://tracker.test/x",
            Some("TRACKER.TEST."),
            ResourceType::Script
        )
        .is_some());
        assert!(evaluate_owned(
            &first_party,
            "https://sub.tracker.test/x",
            Some("nottracker.test"),
            ResourceType::Script
        )
        .is_none());
        assert!(evaluate_owned(
            &first_party,
            "https://sub.tracker.test/x",
            Some("sub.tracker.test.evil.test"),
            ResourceType::Script
        )
        .is_none());
        assert!(evaluate_owned(
            &first_party,
            "https://tracker.test/x",
            Some("127.0.0.1"),
            ResourceType::Script
        )
        .is_none());

        let ip_same = FilterList::from_texts("||127.0.0.1^$first-party\n", None);
        assert!(evaluate_owned(
            &ip_same,
            "https://127.0.0.1/x",
            Some("127.0.0.1"),
            ResourceType::Script
        )
        .is_some());
        assert!(evaluate_owned(
            &ip_same,
            "https://127.0.0.1/x",
            Some("127.0.0.2"),
            ResourceType::Script
        )
        .is_none());
        assert!(evaluate_owned(
            &ip_same,
            "https://127.0.0.1/x",
            Some("127.0.0.1."),
            ResourceType::Script
        )
        .is_some());

        let ip_third_party = FilterList::from_texts("||127.0.0.1^$third-party\n", None);
        assert!(evaluate_owned(
            &ip_third_party,
            "https://127.0.0.1/x",
            Some("page.test"),
            ResourceType::Script
        )
        .is_some());
        assert!(evaluate_owned(
            &ip_third_party,
            "https://127.0.0.1/x",
            Some("127.0.0.2"),
            ResourceType::Script
        )
        .is_some());
        assert!(evaluate_owned(
            &ip_third_party,
            "https://127.0.0.1/x",
            Some("127.0.0.1"),
            ResourceType::Script
        )
        .is_none());

        let ipv6 = FilterList::from_texts("||[::1]^$first-party\n", None);
        assert!(evaluate_owned(
            &ipv6,
            "https://[::1]/x",
            Some("[::1]"),
            ResourceType::Script
        )
        .is_some());
        assert!(evaluate_owned(
            &ipv6,
            "https://[::1]/x",
            Some("page.test"),
            ResourceType::Script
        )
        .is_none());

        let conflict = FilterList::from_texts("||tracker.test^$third-party,first-party\n", None);
        assert_eq!(conflict.stats().blocks, 1);
        for document_host in [None, Some("tracker.test"), Some("page.test")] {
            assert!(evaluate_owned(
                &conflict,
                "https://tracker.test/x",
                document_host,
                ResourceType::Script
            )
            .is_none());
        }
    }

    #[test]
    fn domain_option_include_exclude_and_none() {
        let include = FilterList::from_texts("||dom.test^$domain=example.com|other.test\n", None);
        for document_host in [
            "example.com",
            "sub.example.com",
            "other.test",
            "a.b.other.test",
        ] {
            assert!(evaluate_owned(
                &include,
                "https://dom.test/x",
                Some(document_host),
                ResourceType::Script
            )
            .is_some());
        }
        for document_host in ["notexample.com", "bad.com", "example.com.evil.test"] {
            assert!(evaluate_owned(
                &include,
                "https://dom.test/x",
                Some(document_host),
                ResourceType::Script
            )
            .is_none());
        }
        assert!(
            evaluate_owned(&include, "https://dom.test/x", None, ResourceType::Script).is_none()
        );

        let exclude_only = FilterList::from_texts("||dom.test^$domain=~bad.com\n", None);
        assert!(evaluate_owned(
            &exclude_only,
            "https://dom.test/x",
            Some("bad.com"),
            ResourceType::Script
        )
        .is_none());
        assert!(evaluate_owned(
            &exclude_only,
            "https://dom.test/x",
            Some("sub.bad.com"),
            ResourceType::Script
        )
        .is_none());
        assert!(evaluate_owned(
            &exclude_only,
            "https://dom.test/x",
            Some("good.com"),
            ResourceType::Script
        )
        .is_some());
        assert!(evaluate_owned(
            &exclude_only,
            "https://dom.test/x",
            None,
            ResourceType::Script
        )
        .is_some());

        let both =
            FilterList::from_texts("||dom.test^$domain=example.com|~admin.example.com\n", None);
        assert!(evaluate_owned(
            &both,
            "https://dom.test/x",
            Some("admin.example.com"),
            ResourceType::Script
        )
        .is_none());
        assert!(evaluate_owned(
            &both,
            "https://dom.test/x",
            Some("sub.admin.example.com"),
            ResourceType::Script
        )
        .is_none());
        assert!(evaluate_owned(
            &both,
            "https://dom.test/x",
            Some("www.example.com"),
            ResourceType::Script
        )
        .is_some());
    }

    #[test]
    fn domain_option_invalid_values_are_skipped() {
        let invalid_lines = [
            "||dom.test^$domain=",
            "||dom.test^$domain=foo/bar",
            "||dom.test^$domain=foo*bar",
            "||dom.test^$domain=foo^bar",
            "||dom.test^$domain=foo bar",
            "||dom.test^$domain=example.com|",
            "||dom.test^$domain=|example.com",
            "||dom.test^$domain=~",
            "||dom.test^$domain=example.com|~",
            "||dom.test^$domain=exa\tmple.com",
        ];
        let text = invalid_lines.join("\n");
        let list = FilterList::from_texts("", Some(&text));
        assert_eq!(list.stats().blocks, 0);
        assert_eq!(list.stats().user_blocks, 0);
        assert_eq!(list.stats().skipped, invalid_lines.len());
        for line in invalid_lines {
            assert!(!line.is_empty());
        }
    }

    #[test]
    fn unknown_empty_and_malformed_options_are_skipped() {
        let user =
            "||u.test^\n||u.test^$bogus\n||u.test^$\n||u.test^$script,\n||u.test^$,,script\n";
        let list = FilterList::from_texts("", Some(user));
        let stats = list.stats();
        assert_eq!(stats.blocks, 1);
        assert_eq!(stats.user_blocks, 1);
        assert_eq!(stats.skipped, 4);
        assert_eq!(
            evaluate_owned(
                &list,
                "https://u.test/x",
                Some("page.test"),
                ResourceType::Script
            ),
            Some("||u.test^".to_string())
        );
    }

    #[test]
    fn cosmetic_and_regex_rules_are_skipped() {
        let user = "\
example.com##.ad
example.com#@#.ad
example.com#?#div:has(a)
example.com#$#.ad { display: none; }
example.com#%#//scriptlet('x')
/ads[0-9]+/
/regex/$script
||ok.test^
";
        let list = FilterList::from_texts("", Some(user));
        let stats = list.stats();
        assert_eq!(stats.blocks, 1);
        assert_eq!(stats.user_blocks, 1);
        assert_eq!(stats.skipped, 7);
        assert!(blocked(&list, "https://ok.test/x"));
    }

    #[test]
    fn exceptions_override_blocks_and_respect_options() {
        let user = "\
||example.com^
||sub.example.com^
@@||example.com/allow^
@@||sub.example.com^$script
";
        let list = FilterList::from_texts("", Some(user));
        let stats = list.stats();
        assert_eq!(stats.blocks, 2);
        assert_eq!(stats.exceptions, 2);
        assert_eq!(stats.user_blocks, 2);
        assert_eq!(stats.user_exceptions, 2);
        assert_eq!(
            evaluate_owned(
                &list,
                "https://example.com/ad.js",
                Some("page.test"),
                ResourceType::Script
            ),
            Some("||example.com^".to_string())
        );
        assert!(evaluate_owned(
            &list,
            "https://example.com/allow/x",
            Some("page.test"),
            ResourceType::Script
        )
        .is_none());
        assert!(evaluate_owned(
            &list,
            "https://sub.example.com/x",
            Some("page.test"),
            ResourceType::Script
        )
        .is_none());
        assert_eq!(
            evaluate_owned(
                &list,
                "https://sub.example.com/x",
                Some("page.test"),
                ResourceType::Image
            ),
            Some("||example.com^".to_string())
        );
    }

    #[test]
    fn evaluate_returns_raw_trimmed_rule_line() {
        let list = FilterList::from_texts("", Some("  ||Raw.Example^$script,third-party  \n"));
        assert_eq!(
            evaluate_owned(
                &list,
                "https://raw.example/x.js",
                Some("page.test"),
                ResourceType::Script
            ),
            Some("||Raw.Example^$script,third-party".to_string())
        );
    }

    #[test]
    fn stats_count_bundled_and_user_separately() {
        let bundled = "||bundle.test^\n@@||bundle-allow.test^\n";
        let user = "\
! comment
||user.test^
@@||allowed.test^
0.0.0.0 hosts.test
example.com##.ad
||bad.test^$unknown
";
        let list = FilterList::from_texts(bundled, Some(user));
        assert_eq!(
            list.stats(),
            ListStats {
                blocks: 3,
                exceptions: 2,
                user_blocks: 2,
                user_exceptions: 1,
                skipped: 2,
            }
        );
        assert_eq!(
            evaluate_owned(&list, "https://bundle.test/x", None, ResourceType::Other),
            Some("||bundle.test^".to_string())
        );
        assert_eq!(
            evaluate_owned(&list, "https://hosts.test/x", None, ResourceType::Other),
            Some("||hosts.test^".to_string())
        );
        assert!(
            evaluate_owned(&list, "https://allowed.test/x", None, ResourceType::Other).is_none()
        );
    }

    #[test]
    fn load_user_file_missing_valid_and_skipped() {
        let temp = TempDir::new("load");
        let missing = FilterList::load_user_file(&temp.path().join("missing.txt"));
        assert_eq!(missing.stats().user_blocks, 0);
        assert_eq!(missing.stats().user_exceptions, 0);
        assert_eq!(missing.stats().skipped, 0);
        assert!(missing.stats().blocks > 0);

        let valid_path = temp.path().join("valid.txt");
        fs::write(&valid_path, "||valid.test^\n@@||valid-allowed.test^\n").unwrap();
        let valid = FilterList::load_user_file(&valid_path);
        assert_eq!(valid.stats().user_blocks, 1);
        assert_eq!(valid.stats().user_exceptions, 1);
        assert_eq!(valid.stats().skipped, 0);
        assert_eq!(
            evaluate_owned(
                &valid,
                "https://valid.test/x",
                Some("page.test"),
                ResourceType::Script
            ),
            Some("||valid.test^".to_string())
        );
        assert!(evaluate_owned(
            &valid,
            "https://valid-allowed.test/x",
            Some("page.test"),
            ResourceType::Script
        )
        .is_none());
        assert_eq!(
            evaluate_owned(
                &valid,
                "https://adform.net/x",
                Some("page.test"),
                ResourceType::Script
            ),
            Some("||adform.net^".to_string())
        );

        let skipped_path = temp.path().join("skipped.txt");
        fs::write(
            &skipped_path,
            "! comment\nexample.com##.ad\n||ok.test^\n||bad.test^$bogus\n",
        )
        .unwrap();
        let skipped = FilterList::load_user_file(&skipped_path);
        assert_eq!(skipped.stats().user_blocks, 1);
        assert_eq!(skipped.stats().skipped, 2);
        assert!(blocked(&skipped, "https://ok.test/x"));
    }

    #[test]
    fn bundled_rules_are_clean_unique_and_parse_without_skips() {
        let list = FilterList::bundled();
        let stats = list.stats();
        assert_eq!(stats.skipped, 0);
        assert_eq!(stats.exceptions, 0);
        assert_eq!(stats.user_blocks, 0);
        assert_eq!(stats.user_exceptions, 0);
        let mut seen = std::collections::HashSet::new();
        let mut rule_count = 0;
        for line in BUNDLED_RULES.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with('#') {
                continue;
            }
            rule_count += 1;
            assert!(trimmed.starts_with("||") && trimmed.ends_with('^'));
            let domain = &trimmed[2..trimmed.len() - 1];
            assert!(!domain.ends_with(".test"));
            assert!(seen.insert(domain.to_string()), "duplicate domain {domain}");
        }
        assert_eq!(rule_count, 90);
        assert_eq!(stats.blocks, rule_count);
        assert_eq!(seen.len(), rule_count);
    }

    #[test]
    fn bundled_blocks_fixture_targets_and_allows_controls() {
        let list = FilterList::bundled();
        let targets = [
            "adform.net",
            "adsafeprotected.com",
            "bat.bing.com",
            "ct.pinterest.com",
            "tr.snapchat.com",
            "cdn.branch.io",
        ];
        for target in targets {
            let exact = format!("https://{target}/pixel.js");
            assert_eq!(
                evaluate_owned(&list, &exact, Some("page.test"), ResourceType::Script),
                Some(format!("||{target}^"))
            );
            let subdomain = format!("https://sub.{target}/pixel.js");
            assert!(
                evaluate_owned(&list, &subdomain, Some("page.test"), ResourceType::Script)
                    .is_some(),
                "subdomain of {target} should be blocked"
            );
        }
        for allowed in [
            "https://page.test/app.js",
            "https://page.test/style.css",
            "https://not-a-tracker.test/app.js",
            "https://sub.not-a-tracker.test/image.png",
        ] {
            assert!(
                evaluate_owned(&list, allowed, Some("page.test"), ResourceType::Script).is_none(),
                "{allowed} should be allowed"
            );
        }
    }

    #[test]
    fn bundled_blocks_all_old_tracker_hosts_as_third_party_subresources() {
        let list = FilterList::bundled();
        assert_eq!(OLD_TRACKER_HOSTS.len(), 56);
        for host in OLD_TRACKER_HOSTS {
            let exact = format!("https://{host}/resource.js");
            assert!(
                evaluate_owned(&list, &exact, Some("page.test"), ResourceType::Script).is_some(),
                "{host} should be blocked"
            );
            let subdomain = format!("https://cdn.{host}/resource.js");
            assert!(
                evaluate_owned(&list, &subdomain, Some("page.test"), ResourceType::Image).is_some(),
                "subdomain of {host} should be blocked"
            );
        }
    }
}
