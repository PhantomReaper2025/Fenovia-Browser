# Changelog

## Unreleased — candidate security, reliability and usability upgrades

- Replace silent HTTPS downgrade with an explicit one-time insecure HTTP action after generic upgrade failures. No fallback on certificate failures, no session-wide host bypass.
- Refuse competing browser processes that use the same profile using an OS advisory lock. URL handoff remains future work.
- Download workers refuse HTTPS-to-HTTP redirects and credential-bearing redirect targets; completed files are published without overwriting an existing destination.
- Connect the address bar to the local suggestion engine (keyboard and mouse selection, credential-bearing URLs excluded).
- Add locked engine-independent Rust tests and a read-only GitHub Actions core-check workflow; full app build and unit tests pass; Xvfb integration testing remains a release gate.

## 1.3.0 — 2026-12-24 (P0.4 HTTPS-first navigations + fallback, P0.5 native error pages/crash recovery)

Minor release on top of the already-pushed 1.2.0. P0.4 extends the
HTTPS-first policy from the address-bar path to all Fenovia-controlled
navigation entry points and adds a bounded one-shot HTTPS→HTTP fallback
with a session-only per-host downgrade; P0.5 adds a native in-content
error page with Retry/Reload and Back plus crash recovery. These add
user-facing capability and change web security behavior, so the version
bumps to 1.3.0. There are no UI chrome/internal-page design changes and no
persisted-state schema changes; P0.1/P0.2/P0.3 behavior (throttling,
liquid scissoring/pacing, request filters, cookie shield) is unchanged.
Scope: per the UPGRADES order, the next P0 items after P0.3 are P0.4
HTTPS-first and P0.5 error pages; address-bar suggestions are P1.3 and
were **not** part of this wave. Both P0.4 and P0.5 are
engine-limited/synthetic-hook implementations as detailed below.

### Added

- **Shared HTTPS-first policy** (`shell/src/url_util.rs`; 6 new tests,
  url_util total 18):
  - `SecureTarget { url, upgraded }`, `navigation_host_key(host)`, and
    `secure_navigation_target(url, shield_https, downgraded_hosts)`.
  - Only `http` URLs are upgraded when the HTTPS shield is on; shield off
    and non-http/https URLs are unchanged. The policy skips
    localhost/loopback/private IPv4/`::1`/`.local`/`.localhost` through
    `is_local_host`, and respects per-session downgraded host keys. An
    upgrade changes the scheme to `https`, drops an explicit `:80` port,
    and preserves non-80 ports, path, query, and fragment.
- **Error-page model** (`shell/src/page_error.rs`, new; 5 unit tests):
  - `ErrorKind { Load, Certificate, HttpsFallbackFailed, Crash }` and
    `PageError { url, retry_url, kind, detail }` with constructors
    `load`, `certificate`, `https_fallback_failed`, and `crash`.
  - `from_servo_error_title` maps Servo's built-in error HTML titles
    exactly (`Error loading page` → Load, `Certificate error` →
    Certificate); other titles return `None`.
  - Headings/messages/actions: load/certificate/fallback-failed share
    heading `This page couldn't be loaded` and `Retry`; crash uses
    heading `Page crashed` and `Reload`. Crash detail collapses ASCII
    control characters/newlines to spaces, trims, returns `None` when
    empty, and caps at 160 chars plus `…` when longer.
- **Native error page** (P0.5, `main.rs`; no chrome/toolbar changes):
  - Rendered in the content rect in the existing glass-card/pill design
    language: `glass_surface` card, heading, URL, wrapped message, violet
    Retry/Reload pill, and a Back pill (disabled when the WebView cannot
    go back). The WebView is hidden/unfocused through
    `sync_webview_focus` when `tab.error.is_some()`, frame-ready is
    ignored, and egui owns mouse/keyboard/IME/wheel routing for the page
    via `active_web_content()`. The liquid shader returns to full-screen
    on the error page (scissored only on actual WebView content), and the
    draw branch skips `paint_webview` while an error is active.
  - `Tab.error: Option<PageError>`; `Command::ErrorRetry` and
    `Command::ErrorBack`. Retry clears error/fallback state, applies the
    shared HTTPS-first policy to `retry_url`, and loads it; Back clears
    the error and calls `go_back(1)` only when `can_go_back` (otherwise
    the button is disabled and it is a no-op). Browser Back/Reload/
    HardReload route to error actions when an error is active; Forward
    is ignored in error state; find/zoom are gated off the hidden
    WebView.
- **Crash recovery** (`notify_crashed`): sets a native
  `PageError::crash(tab.url, tab.url, reason)` (`Page crashed` heading,
  `Reload`, sanitized detail) instead of only a title, hides the
  WebView, saves the session, and updates the window title. Reload/Retry
  clears the error and loads the tab URL; the WebView handle remains
  valid and `reload()`/`load()` recover (Servo replaces the pipeline and
  loads `crash.html`, which our native page overrides).
- **Synthetic error hook** (`FENOVIA_TEST_ERROR`): parsed once via
  `OnceLock` with the same truthy rules as the other env flags (unset,
  empty, `0`, `false`, `no`, `off` = none); case-insensitive `crash`
  selects Crash and any other truthy value selects Load. It injects once
  on the first Web `LoadStatus::Complete` via `test_error_injected`,
  using the same `PageError`/`draw_error_page` UI path, and is then
  consumed so Retry/Reload loads the real page. Note: the synthetic
  crash sets the crash error UI directly and does **not** invoke
  `notify_crashed` (no real pipeline panic is forced; the real callback
  code was audited/integrated with the same model).

### Changed

- **HTTPS-first applied to all Fenovia-controlled navigations**:
  `new_tab` now applies the shared policy to CLI startup URLs, restored
  session tabs, and reopened closed tabs; `navigate_active` (address bar,
  new-tab dials, bookmarks, history, Home/OpenPage) uses the same policy,
  and its download-extension check/start receives the upgraded URL.
  Session-only `https_downgraded: RefCell<HashSet<String>>` tracks hosts
  downgraded for the current process; per-tab
  `https_fallback: Option<HttpsFallback>` plus `fallback_in_progress`
  tracks the one-shot attempt.
- **One-shot HTTPS→HTTP fallback** on Servo error titles detected at
  `LoadStatus::Complete` using exact
  `page_error::from_servo_error_title` matches (Servo failures emit
  Started/URL/title/HeadParsed/Complete, so `Stopped` is not used).
  `notify_page_title_changed` skips recording error titles. When an
  upgraded HTTPS URL fails and its normalized host key is not yet
  downgraded: record the host key in the session downgrade set, clear the
  fallback, set the tab URL/title to the original HTTP URL, rewrite the
  newest history entry from the failed HTTPS URL to the original HTTP URL
  with a host-placeholder title, kick the loading sweep, and
  `webview.load(original_http)`. Subsequent navigations to that host use
  HTTP directly for the rest of the session (no further HTTPS attempts).
  A second failure (HTTP fallback fails) produces the
  `HttpsFallbackFailed` native error card and no loop. History/provenance/
  session save are updated. Downgrade is surfaced only by the existing
  address bar showing `http://...`; no new UI chrome or badge was added.
  Direct un-upgraded HTTPS failures (including `https://...`) produce the
  Load/Certificate native error without fallback.
- **Guard for stale initial `about:blank` callbacks** in
  `notify_url_changed` racing address-bar navigation, so fallback
  metadata is not cleared and a blank URL does not overwrite the pending
  navigation. Error/fallback history title/URL handling avoids error-title
  pollution.
- `#[allow(dead_code)]` on `mod page_error` was removed now that the
  module is used.
- Test suite grows 58 → **69**: filters 17, url_util 18, page_error 5,
  downloads 10, shortcuts 11, storage 8.

### Fixed

- App-controlled navigations other than the address-bar path (CLI
  startup, restored session, reopened closed tab, new-tab dials,
  bookmarks, history, Home/OpenPage) now share the HTTPS-first upgrade
  instead of remaining HTTP.
- Failed upgraded HTTPS navigations no longer dead-end at Servo's
  plain-text error page: they fall back once to HTTP, and if that also
  fails they show a native action card instead of looping.
- Renderer crashes and load/certificate failures now show a native
  in-content error state with working Retry/Reload and (when available)
  Back, instead of a title-only crashed state or a dead page.
- Error document titles no longer pollute tab/history titles, and stale
  initial `about:blank` URL callbacks no longer clobber a pending
  navigation or clear fallback metadata.

### Verification

- Build/tests: `cargo check --offline --locked --all-targets` 0 warnings;
  `cargo test --offline --locked` **69 passed** (filters 17, url_util 18,
  page_error 5, downloads 10, shortcuts 11, storage 8); `cargo build
  --release --offline --locked` clean; HEAD still `56f464d`.
- **Fixture measurements** (fixed local proxy/CONNECT+CA fixture in
  `/tmp/fenovia-p04`, fixed pages, no external network):
  - **App-controlled HTTPS coverage**: baseline **0/2** — CLI
    `http://page.test/secure.html` stayed HTTP:80 `tls=false` and a
    restored session HTTP tab stayed HTTP:80 `tls=false`; after **2/2**
    both used HTTPS:443 `tls=true`, and the persisted session state held
    `https://...`. The address bar was already 1/1 HTTPS both (baseline
    and after). CLI/reopen/restored now share the policy.
  - **Local exclusions**: CLI `http://127.0.0.1:8765/light.html` and
    address bar `http://localhost:8765/light.html` stayed HTTP direct in
    both baseline and after (no proxy/upgrade; titles `Light`). Unit
    tests cover localhost/loopback/private IPv4/`::1`/`.local`/
    `.localhost` and port 80 vs 8080 plus downgraded host behavior.
  - **Fallback**: baseline `http://tlsfail.test/fallback.html` upgraded
    to HTTPS, failed (2× CONNECT :443 `tls=true`), had **no HTTP
    fallback** and no `/fallback.html` GET, with title
    `Error loading page — Fenovia` (Servo plain text). After: 2× CONNECT
    :443 `tls=true` (Servo retry) then 1× CONNECT :80 `tls=false` +
    HTTP GET `/fallback.html`, title `Fallback Page — Fenovia`, address
    bar/state `http://tlsfail.test/fallback.html`, no loop. Later in the
    same session `http://tlsfail.test/second.html` went directly over
    HTTP GET; `tlsfail:443` CONNECT count stayed 2→2 (**delta 0**),
    title `Second Page — Fenovia` (per-host session downgrade verified).
    Fresh CLI fallback and session-restore fallback also passed with the
    same 2× :443 + 1× :80 + HTTP GET.
  - **Fallback both-fail**: `http://bad.test/fail.html` after did
    2× CONNECT :443 + 2× CONNECT :80 (bounded, no loop) and showed the
    native fallback-failed card message `The secure connection failed and
    the HTTP fallback also failed.`; baseline `http://bad.test` did 2× :80
    only with a raw engine error.
  - **Native error pages**: baseline `https://bad.test/fail.html` showed
    Servo raw plain-text `Error loading page — Fenovia`; after showed the
    native glass card with window title `This page couldn't be loaded —
    Fenovia`, heading/URL/message/buttons. The direct HTTPS error card
    message was `The page could not be loaded. Check the address and your
    connection.`, with Retry and disabled Back. Baseline had no actions.
  - **Error actions** (xdotool coords ~Retry(387,532), Back(472,532),
    Reload(398,532)): on the direct HTTPS error, disabled Back was a
    no-op and CONNECT count stayed 2; Retry kept the error and CONNECT
    :443 went 2→4 (+2, retried). History case: load
    `https://page.test/secure.html`, then hit the bad.test error, click
    Back → returned `Secure Page — Fenovia` within 0.5 s with no extra
    page.test fetch and bad.test count stayed 2. Screenshots
    (`after-error-https`, `after-error-fallback`, `after-error-back`,
    `synthetic-load`, `synthetic-crash`, etc.) identify as 1280×800.
  - **Synthetic hook**: `FENOVIA_TEST_ERROR=load` on the local light page
    showed the native load card; Retry loaded the real
    `Light — Fenovia` (server saw a 2nd GET). `FENOVIA_TEST_ERROR=crash`
    showed the native crash card heading `Page crashed`, URL, message
    `The page crashed while rendering. simulated renderer crash`,
    Reload, and disabled Back; Reload loaded the real `Light — Fenovia`
    (2nd GET). The hook was consumed once; real `notify_crashed` was not
    invoked.
  - **Engine-limited gaps measured honestly**:
    - In-page JS navigation: after CLI `http://page.test/links.html`
      upgraded its initial document to HTTPS, script navigation to
      `http://page.test/secure.html` remained HTTP:80 `tls=false` (title
      `Secure Page`). Servo 0.9 has no safe delegate/policy hook for
      in-page navigations (cancel+load risks a pending-navigation wedge;
      `request_navigation` lacks frame/method info; global
      `network_enforce_tls_enabled` breaks local/private exclusions and
      lacks fallback). Baseline was HTTP for both.
    - Iframe: after top `/frame.html` served HTTPS, child
      `http://page.test/frame-child.html` was not requested; Servo showed
      `Blocked as mixed content`, title `Frame Fixture` (baseline loaded
      the child over HTTP).
    - POST form: after the initial GET upgraded to HTTPS, POST action
      `http://page.test/post-target.html` still went HTTP:80 `tls=false`
      with body `field=post-value`, title `Post Target` (baseline HTTP
      GET+POST); non-GET/forms are not upgraded.
    - Redirect hops/subresources: cannot be upgraded with real embedder
      hooks (Servo `WebResourceRequest.url` reports the original URL on
      redirects; no mutation/redirect hook); documented residual, not
      claimed fixed.
  - **Smoke/design**: fresh config captures exited 0 with **0-byte** logs
    at 1280×800. Settings **AE=0** exact (`34c26fde…8aefc`), Web **AE=0**
    exact (`75fb9640…02e02`), NewTab differed only in the clock/date rect
    (1142 px, bbox x546–733 y455–467). The xdotool interaction script
    passed both scenarios rc=0 (search engine Google, restore-tabs false,
    History/session, Light↔Settings, 0-byte log).

### Limitations and upstream notes

- **P0.4 is partial and engine-limited**: in-page JS navigations are not
  upgraded; iframe child navigations to HTTP are not requested and show
  as mixed-content blocked; POST/non-GET forms are not upgraded; redirect
  hops and subresources cannot be upgraded with Servo 0.9 embedder hooks
  (the callback reports the original URL on redirects and exposes no
  mutation/redirect hook). Local/private exclusions and the session
  downgrade set apply only to Fenovia-controlled navigations. Downgrade
  is surfaced only by the address bar showing `http://...` (no new UI
  chrome/badge); the downgrade set is session-only and resets on restart.
- **Error detection is heuristic**: the native error state and fallback
  trigger on exact Servo built-in error titles (`Error loading page`,
  `Certificate error`) observed at `LoadStatus::Complete`;
  `LoadStatus::Stopped` is not used because failures emit
  Started/URL/title/HeadParsed/Complete. Other failure pages or titles
  may not trigger the native state. Cancelling/retrying uses
  `webview.load`/`reload`; no additional engine error taxonomy is
  exposed.
- **Synthetic crash hook**: `FENOVIA_TEST_ERROR=crash` sets the crash
  error UI directly and does not invoke `notify_crashed` or force a real
  renderer pipeline panic. The real `notify_crashed` callback was audited
  and wired to the same `PageError`/native UI model (WebView handle
  remains valid; `reload()`/`load()` recover), but only the synthetic UI
  path was exercised in the fixture.
- **Scope**: address-bar suggestions/autocomplete is P1.3 and was not
  implemented in this wave. No new UI chrome, internal-page design, or
  persisted-state schema changes; P0.1/P0.2/P0.3 behavior and
  filter/cookie-shield limits are unchanged. P0.6 (CI automation) and
  P0.7 (performance baseline) remain open.

## 1.2.0 — 2026-12-24 (P0.3: request filters, user lists, cookie hardening)

Adds P0.3: a request filter engine with a curated offline domain list and a
user list file, broader request/navigation coverage via both Servo
delegates plus a navigation hook, explicit request cancellation, opt-in
shield diagnostics, and stronger JavaScript cookie shielding with cookie-jar
clearing on enable. This is a minor version because it adds user-facing
capability, but there are no UI or design changes (the chrome, internal
pages, and liquid shader are pixel-unchanged) and no persisted-state schema
changes. P0.1/P0.2 behavior is unchanged from 1.1.1.

### Added

- **Filter engine** (`shell/src/filters.rs`, new; 17 unit tests):
  - **Bundled curated offline list**: 90 unique domains — all 56 prior
    tracker hosts plus 34 curated ad/analytics/social-pixel domains,
    including `adform.net`, `adsafeprotected.com`, `bat.bing.com`,
    `ct.pinterest.com`, `tr.snapchat.com`, and `cdn.branch.io`.
  - **ABP/uBO-compatible subset**: `!`/`#` comments; hosts-file lines
    (`0.0.0.0`/`127.0.0.1`/`:: domain`) converted to `||domain^`; `||`
    domain anchor at hostname label boundaries; `^` separator (end of URL
    or a non-alphanumeric byte other than `_`, `-`, `.`, `%`); `*` wildcard;
    leading single `|` start anchor and trailing single `|` end anchor;
    literal substrings; case-insensitive matching on the canonical URL
    minus fragment; a dynamic-programming matcher with no regex crate.
  - **Options after the last `$`**: resource types (`document`,
    `subdocument`/`frame`, `script`, `stylesheet`/`css`, `image`, `font`,
    `xmlhttprequest`/`xhr`, `websocket`, `media`, `ping`, `other`) and
    negated `~type`; party options (`third-party`/`3p`,
    `~third-party`/`~3p`, `first-party`/`1p`, `~first-party`/`~1p`);
    `domain=a|b|~c` (positive entries require a match, negatives reject; no
    document host makes positive entries fail); unknown or empty options
    skip the whole rule; regex (`/.../`) and cosmetic
    (`##`/`#@#`/`#?#`/`#$#`/`#%#`) rules are skipped and counted.
  - **Semantics**: `@@` exceptions are evaluated first and override blocks;
    the first matching block rule's raw line is returned. Same-site is
    label-boundary suffix/equality (IPs equal-only), with no Public Suffix
    List. Rule changes require a restart.
  - **User list file**: `$XDG_CONFIG_HOME/fenovia/filters.txt` (fallback
    `$HOME/.config/fenovia/filters.txt`; same directory as `state.json` via
    `state_path().with_file_name("filters.txt")`). A missing file is
    silent; read errors and skipped user rules are logged once as
    `[fenovia] filters: ...`; a valid file is silent.
    `FilterList::load_user_file` loads it at startup alongside the bundled
    rules.
- **Direct dependency**: `content-security-policy = "0.9"` in
  `shell/Cargo.toml` (already present in the lockfile at 0.9.0; the lock
  diff only adds it to `fenovia`'s dependency list) to map Servo
  `Destination` variants to filter resource types.
- **Broader interception coverage** (`main.rs`):
  - `WebViewDelegate::load_web_resource` now routes through
    `handle_web_resource("webview", load)`; a new `GlobalDelegate`
    implements `ServoDelegate::load_web_resource` → `"global"` and is
    installed with `servo.set_delegate(...)`. `load_web_resource` covers
    main documents, iframes, scripts/workers, styles, images, fonts, media,
    XHR/fetch, EventSource/WebSocket handshakes, prefetch/favicon, and
    redirect re-fetch. `ServoDelegate` covers requests with no WebView
    target (beacons, CSP reports, service-worker-originated loads) but has
    no first-party attribution or WebView handle.
  - New `WebViewDelegate::request_navigation` checks the filter for
    script/iframe navigations and calls `request.deny()` on a match with
    source `"navigation"`; non-matching requests drop and are allowed.
    Embedder `WebView::load` bypasses this hook but is still caught by
    `load_web_resource`.
  - `Destination` mapping: `Document`→Document; `Frame`/`IFrame`→
    Subdocument; `Script`/`Worker`/`SharedWorker`/`ServiceWorker`/
    `AudioWorklet`/`PaintWorklet`→Script; `Style`/`Xslt`→Stylesheet;
    `Image`→Image; `Font`→Font; `Audio`/`Video`/`Track`→Media;
    `Report`→Ping; `None` + `Upgrade: websocket` header→WebSocket; other
    `None` (fetch/XHR/EventSource/beacon)→XmlHttpRequest;
    `Embed`/`Object`/`Manifest`/`Json`/`Text`/`WebIdentity`→Other.
- **Explicit cancellation**: matching requests are cancelled with
  `load.intercept(WebResourceResponse::new(url)).cancel()` (network error /
  `Load cancelled`), not answered with an empty 200. Main-frame embedder
  loads are filtered too (cancelled; the title falls back to the host).
- **Opt-in block logging**: `FENOVIA_SHIELD_LOG` (truthy; same parsing as
  `FENOVIA_STILL`, unset = silent) prints
  `[fenovia] shield block source=<webview|global|navigation> host=<host>
  type=<Debug> rule=<raw rule>` to stderr.
- **Cookie hardening** (`COOKIE_SHIELD_SCRIPT`): the `UserScript` now first
  tries to expire existing readable `document.cookie` names for path `/`
  and the current directory, then overrides the `document.cookie` getter
  to `''` and the setter to a no-op (all inside `try/catch`). When the
  cookie shield transitions from off to on (startup with it enabled or a
  toggle off→on in the shield popup), `apply_shield` also calls
  `servo.site_data_manager().clear_cookies(None)` (clearing public and
  private cookie jars) before adding the script. Disabling removes the
  script; toggling trackers or HTTPS while cookies stay enabled does not
  clear the jar again. The script applies to new/reloaded documents; no
  automatic reload of existing documents.

### Changed

- `url_util.rs` no longer owns `TRACKER_HOSTS`/`is_tracker_host` (its
  tracker test was removed; url_util tests 13→12); filter matching lives in
  `filters.rs`. The shield counter still increments once per matching
  interception callback and the shield popup footer text
  (`"{n} tracker requests blocked"`, shown only when `n > 0`, session-only)
  and popup markup are unchanged.
- No UI/design changes, no persisted-state schema changes, and no changes
  to P0.1/P0.2 throttling, liquid scissoring, or pacing behavior.

### Verification

- Build/tests: `cargo check --offline --locked --all-targets` 0 warnings;
  `cargo test --offline --locked` **58 passed** (filters 17, url_util 12,
  downloads 10, shortcuts 11, storage 8); `cargo build --release --offline
  --locked` clean and up to date.
- **Fixture measurements** (fixed local proxy/CONNECT+CA fixture, no
  external network; 4-rule user list including a beacon rule for the final
  build; the baseline ignores user lists, so the same 5-rule fixture is
  used either way):
  - **Distinct fixture resources blocked (server-confirmed absent)**:
    baseline **5** → after **14** (+9, +180%). Blocked after: old 5 + new
    curated 6 + user-list 2 (`userblock.test`,
    `allow-me.test/blocked.js`) + beacon 1 (`beacon-tracker.test` via
    `GlobalDelegate`). Still reached the server as intended: the user-list
    exception `allow-me.test/ok.js`, allowed controls
    `page.test/app.js` and `not-a-tracker.test/ok.png`, and the redirect
    initial request `/redir-pixel`. The redirect target
    `ct.pinterest.com/redirected.png` still leaked (see Limitations), so
    14 of the 15 expected distinct resources were blocked.
  - **Interception/callback log**: with `FENOVIA_SHIELD_LOG=1` the final
    build printed **26** `[fenovia] shield block` lines = 25 `webview` + 1
    `global` (21 Script + 4 Image + 1 XmlHttpRequest). These correspond to
    the 14 distinct blocked resources with duplicated prefetch callbacks: 12
    direct resources fire twice after the first `</script>` (the first
    Google Analytics script fires once), plus the single beacon callback.
    The counter intentionally counts per callback (baseline-equivalent
    semantics; the old 5 would have produced 9 events, inferred from the
    same path rather than logged), so the popup counter is not claimed to
    show 15.
  - **Navigation**: baseline `nav.html` script-navigated to
    `adform.net/landing.html` (title `Ad Landing — Fenovia`, server saw the
    landing request). After: title remains `Nav Fixture — Fenovia`, the
    server sees only page/favicon, and the log shows
    `source=navigation host=adform.net type=Document rule=||adform.net^`.
    Direct main-frame load of `http://adform.net/landing.html`: baseline
    loaded it; after, the server received 0 requests, the title stayed
    `adform.net — Fenovia`, and the log showed `source=webview`.
  - **Cookies**: baseline `/cookies.html` (Set-Cookie
    `netcookie=1; Path=/; Max-Age=3600`, JS trying `jscookie=1`, then
    `/cookie-check.png`) sent `Cookie: netcookie=1` (no jscookie). After:
    `/cookie-check.png` sends **no Cookie header** — the enhanced script
    cleared the readable Set-Cookie at document start and jscookie was
    never set. A supplemental `Set-Cookie: onlyhttp=1; HttpOnly` fixture
    still sent `Cookie: onlyhttp=1` to `/cookie-check.png` (engine
    limitation). `clear_cookies(None)` on startup/toggle is implemented but
    not externally observable here because the jar is in-memory; no
    broader claim is made.
  - **Smoke/design** (fresh config, 1280×800, Xvfb/llvmpipe): newtab,
    settings, and web captures exited 0 with empty app logs; Settings and
    Web had AE=0 and identical sha256 against baseline
    (`34c26fde…58aefc` and `75fb9640…5f902`); NewTab differed only in the
    clock/date rect (1078 changed pixels, bbox x564–732 y455–467), so all
    liquid/UI pixels are identical. The manual Xvfb/xdotool interaction
    pass passed both scenarios with empty logs (search engine Google,
    restore-tabs false, History title/session, tab-switch titles).

### Limitations and upstream notes

- **Servo 0.9 cookie API (audited)**: there is no public HTTP
  Cookie/Set-Cookie policy or hook, no third-party cookie preference, and
  no response interception; `document.cookie` writes go to the engine jar
  with `NonHTTP`. `Servo::site_data_manager()` exposes
  `clear_cookies(None)` (clears public+private jars),
  `clear_session_cookies`, `clear_site_data`, `cookies_for_url*`, and
  `set_cookie_for_url`; `UserContentManager` provides `UserScript`; the
  only cookie pref is `dom_cookiestore_enabled`, with no cookie-blocking
  pref. True per-request HTTP cookie blocking is impossible without
  patching Servo. Consequently HttpOnly cookies are unaffected, cookies set
  by XHR/Set-Cookie after the document script ran are not cleared, and the
  script only affects new/reloaded documents (existing documents need a
  reload). The jar is in-memory in this app; cross-process jar persistence
  was not observed (restart probe sent no Cookie).
- **Redirect URL bug in Servo 0.9**: `http_redirect_fetch` re-enters
  `main_fetch` and the interceptor is called, but Servo 0.9 builds
  `WebResourceRequest.url` from `Request::url()`
  (`servo-net-traits/request.rs:939-941`, `url_list.first()`), not
  `current_url()`. For a followed redirect the callback reports the
  **original** URL with `is_redirect=true`, not the redirect target, so
  filter rules cannot match redirect targets with the embedded API (only a
  blunt `is_redirect` block-all); the fixture redirect target leaked. This
  needs an upstream patch to use `request.current_url()` in
  `request_interceptor.rs:35`.
- **Prefetch duplication**: parser speculative prefetch
  (`servoparser/prefetch.rs`, enabled after the first `</script>` end tag)
  issues a full fetch through the same interceptor, then the real element
  fetch issues a second; both are genuine fetches and both must be blocked
  (otherwise the speculative fetch leaks). No request id or initiator is
  exposed to dedupe them. A `google-analytics`-style first script before
  the first `</script>` gets one callback; later resources get two. The
  shield counter intentionally keeps per-callback increment semantics (no
  dedupe); duplicate callbacks are not duplicate notifications for one
  fetch.
- **Other engine limits**: the callback exposes no request body, initiator,
  or request id, and there is no request modification forwarded to the
  network. `load_web_resource` cancellation can emit Servo script-crate
  `ERROR` lines for cancelled classic scripts (stderr) and page console
  errors. There is no Public Suffix List, regex/cosmetic rules are skipped,
  list edits require a restart, WebSocket filtering covers only the
  handshake, service-worker-originated loads have no first-party
  attribution (and service workers are disabled by default), and downloads
  bypass the filters.

## 1.1.1 — 2026-12-24 (background throttling & liquid cost)

Patch release on top of the already-pushed 1.1.0: adds P0.1 background
WebView throttling/frame coalescing and P0.2 liquid scissor/pacing with
debug instrumentation. No UI elements, features, or design requirements
changed; the design renders pixel-identically.

### Added

- **`FENOVIA_STATS` instrumentation** (unset = silent; truthy parsing is
  the same as `FENOVIA_STILL`): counts `frames_drawn` (`paint_frame`),
  `frames_painted` (actual `webview.paint()`), `frames_ready_active`, and
  `frames_ready_ignored`, printing
  `[fenovia] stats frames_drawn=... frames_painted=... frames_ready_active=... frames_ready_ignored=...`
  to stderr every 5 seconds.
- **Separate focus and visibility state**: `Tab.focused` and `Tab.shown`
  (initialized to Servo's defaults `true, true`), plus
  `AppState.occluded` fed by `WindowEvent::Occluded`. Suspension is
  `occluded || window.is_minimized() == Some(true)`.
- **One-shot still-mode sweep settle**: when `FENOVIA_STILL` freezes the
  continuous loop during the 0.8 s loading sweep, `draw()` schedules a
  one-shot repaint for the remaining sweep duration so captures settle
  deterministically.

### Changed

- **P0.1 background WebView throttling**: `sync_webview_focus()` now
  computes visibility and focus independently and calls
  `WebView::show()`/`hide()` and `set_focused()` only on state changes.
  Only the active `Page::Web` tab is shown when the window is not
  suspended; hidden tabs and WebViews behind internal/NewTab pages are
  hidden. Showing a tab marks `needs_paint` and requests a redraw, and
  sync runs on new tab, navigation, activation, close, load-status, focus,
  occlusion, and resize events. Servo 0.9's `hide()` marks the WebView
  hidden in paint/script, stops CSS animations and
  `requestAnimationFrame`, throttles timers to ~1 Hz minimum, and makes
  `animating()` false; it is not full suspension (network and ≥1 Hz timers
  continue, and Servo 0.9 exposes no separate suspend API).
  `Delegate::notify_new_frame_ready` accepts frames only for the active
  tab when `page == Page::Web`, `shown`, not occluded, and not minimized;
  accepted frames set `needs_paint` and redraw, while all others are
  counted ignored and do not request a repaint. This filters/coalesces
  hidden and internal-page frame-ready redraw storms. `Occluded` events
  are also fed to egui, and no forced redraw is requested while occluded.
- **P0.2 liquid scissor clipping**: `liquid::paint(..., visible, ...)`
  keeps the full-window `PaintCallback`, viewport, and shader uniforms,
  but scissor-clips fragment work to `visible ∩ clip_rect` via
  `gl.scissor`, restoring `info.clip_rect_in_pixels()` afterwards; it
  falls back to the full viewport if the callback viewport is not the full
  screen and skips drawing when the intersection is empty. On the active
  `Page::Web` the visible rect is the top chrome band (`full.min.y` to
  `full.min.y + top_h`: 52 px strip + 56 px toolbar + optional 33 px
  marks) because the opaque WebView blit covers `content_rect` below; on
  NewTab/internal pages (and whenever liquid is actually visible) the full
  rect is used. Shader math and uniforms are unchanged.
- **P0.2 frame pacing**: the continuous refresh request now compensates
  for egui 0.34's `predicted_dt` subtraction by requesting
  `from_secs_f32(1.0 / 60.0) + predicted_dt` (~16.67 ms effective delay;
  the old 16 ms became 0 after subtraction and ran uncapped back-to-back
  on fast GPUs). Gated by `!liquid::still() && !minimized && !occluded`.
  The shader remains a pure function of wall-clock `t`, viewport, pointer,
  and theme, so rendered output at any instant is unchanged.
- **Still mode** (`FENOVIA_STILL`) still freezes shader time at 8 and
  stops the continuous 60 Hz loop, but pending egui/one-shot animation
  repaints can still run; the smoke script forces it.

### Performance

- **Paired A/B** (baseline binary rebuilt from `cec179a` vs final,
  alternating order, 2 reps, 4 s settle / 10 s window, shared 2-vCPU
  llvmpipe, loadavg 3.7–5.65; baseline frame counts from counted
  swap-buffers, final via `FENOVIA_STATS`):
  - `eight_liquid`: CPU per rendered frame 60.78 → 27.49 ms (-54.8%),
    18.55 → 38.89 fps (+109.7%), cores 1.134 → 1.076 (-5.2%).
  - `one_light_liquid`: 48.82 → 27.73 ms/frame (-43.2%), 14.75 → 26.39
    fps (+79.0%), cores 0.719 → 0.732 (+1.7%).
  - `newtab_liquid` (full-screen liquid by design): 79.22 → 79.87
    ms/frame (+0.8%, unchanged), cores 0.709 → 0.667 (-5.9%), fps noise.
  - `eight_still`: 0.723 cores, 12.54 fps, 57.62 ms/frame → 0 cores,
    0 frames; `newtab_still`: 0.746 cores, 9.45 fps, 79.00 ms/frame →
    0 cores, 0 frames.
  Under the oversubscribed 2-vCPU software-GL host the free-running loop
  saturates about one core, so CPU/s stays roughly flat while CPU per
  rendered frame drops ~43–55% on Web pages and fps rises ~80–110%. All
  still configs measured 0.0000 cores in 3/3 unpaired reps. The unpaired
  6-config matrix was noisy under shared-host load drift (for example
  `one_light_liquid` mean -12.8% but median +22%), so paired numbers are
  the evidence; no hardware GPU/battery measurement exists.
- **Pixel proof** (1280×800 Xvfb/llvmpipe, `FENOVIA_STILL=1`):
  baseline → P0.1/P0.2 Settings is AE=0 with identical sha256
  (`34c26fde...aefc`); Web differs only in a 357×2 strip at y97–98
  (714 pixels, fixed frozen sweep); NewTab differs only in the 186×13
  clock/date rect at x547 y455 (baseline total 1075 changed pixels, all
  within the clock rect). P0.1 reference → P0.2 is Settings/Web AE=0
  exact and NewTab differs only in the clock rect, so P0.2 is
  pixel-identical for the design. A separate xdotool pass verified
  persisted Settings changes, Ctrl+L + typed `fenovia://history`, and
  URL/title tab switching with empty logs (0 bytes).

### Fixed

- **Hidden/internal WebView redraw storm**: frame-ready callbacks from
  hidden WebViews or WebViews behind native pages no longer set paint
  state or request redraws; `NewTab-still` and `eight_still` previously
  repainted continuously (diagnostic example: `eight_still` reps showed
  active=224/ignored=1568 and active=192/ignored=1344, versus 0 frames
  drawn and 0 CPU during idle after the fix; `newtab_still` 0 frames /
  0 CPU idle).
- **Frozen loading-sweep artifact**: still-mode captures no longer freeze
  a 2-px sweep segment mid-line (baseline Web capture had the 714-pixel
  357×2 strip at y97–98; fixed capture has none).
- **Uncapped frame loop on fast GPUs**: compensating egui's
  `predicted_dt` subtraction restores an effective ~16.67 ms pacing
  interval.

### Verification and limitations

- `cargo check --offline --locked --all-targets`: 0 warnings;
  `cargo test --offline --locked`: 42 passed, 0 failed;
  `cargo build --release --offline --locked`: 0 warnings.
- Limitations: Servo 0.9 has no full suspend, so hidden WebViews still run
  network requests and timers at ≥1 Hz; the active WebView keeps running
  while the window is visible but unfocused; full-window liquid on
  NewTab/internal pages intentionally keeps full-screen fragment work;
  `FENOVIA_STATS` writes to stderr only when enabled; measurements are
  software GL under Xvfb on a shared 2-vCPU host (no hardware GPU or
  battery data); there is no CI or automated interaction harness yet; the
  smoke script forces `FENOVIA_STILL`; reduced-motion/power-saver modes and
  per-tab frame budgets are not implemented.

## 1.1.0 — 2026-12-24 (native modular shell)

The shell is now a single native Rust process with the chrome, internal
pages, Servo embedding, and persistence split into testable modules. The
1.0.x design language is preserved; the old Resident panel and dial UI stay
removed.

### Added

- **Keyboard shortcuts module** (`shortcuts.rs`): pure mapping from
  winit key/modifier state to browser actions, repeatability rules, and
  tests. Full mapping now covers Alt+T/W/F/L, Alt+Left/Right/Home;
  Ctrl+T/Shift+T/W/L/F/D/R/Shift+R/H/J/Shift+B/Shift+O/,/S, zoom
  Ctrl+=/Ctrl++/Ctrl+-/Ctrl+0, Ctrl+Tab/PageDown and
  Ctrl+Shift+Tab/PageUp; F3/Shift+F3, F5/Shift+F5, F11, and Escape.
- **Closed-tab stack**: closing a tab remembers its URL/internal address
  (cap 20, persisted) and Ctrl+Shift+T reopens the most recent entry.
- **Richer CLI**: `-h/--help`, `-V/--version`, multiple URLs opened as
  tabs, `--new-tab` (opens a New tab when no URL is given), and unknown
  options beginning with `-` ignored. With no URL, the restored session is
  honored only when **Restore tabs on start** is enabled and the saved
  session is non-empty; otherwise a New tab opens.
- **Search engine setting**: cycle DuckDuckGo (default), Google, Bing,
  Brave, and Startpage in Settings; address-bar search uses the selected
  engine, while URL normalization still blocks dangerous schemes.
- **Settings additions**: Search engine selector and **Restore tabs on
  start** toggle alongside Appearance and Show bookmarks bar; all persist.
- **Native page zoom**: per-tab `WebView::set_page_zoom`, clamped
  0.3–3.0, with zoom in/out/reset shortcuts; zoom is reapplied on
  navigation and resize.
- **Window title sync**: the active page title is shown as
  `"<title> — Fenovia"` (with startup fallback `Fenovia`), updating on
  title changes, new tabs, tab switches, and crashes.
- **History improvements**: entries include titles (updated from page
  title/load-complete events), exact-URL dedupe, a 200-entry cap, and a
  **Clear history** action on the History page.
- **Downloads manager** (`downloads.rs`): background worker threads with
  a 15 s connect timeout, 30 s read timeout, 30 s response timeout, a
  Chrome-like `Fenovia/1.1` user agent, rustls platform certificate
  verification, optional environment proxy, unique `.part` files created
  with `create_new`, progress bytes every 256 KiB, throttled UI
  notifications (200 ms), cancellation/removal, a 4 GiB size cap, atomic
  rename into a unique destination, and recovery of stale active records
  as `interrupted`. Records cap at 200 at runtime while preserving active
  records; on startup loaded records are truncated to the first 200 before
  recovery (records beyond 200 are dropped).
- **Downloads UI**: status, time, byte progress, destination path, and
  Cancel/Remove actions, with records persisted.
- **Shield blocked counter**: shield popup footer shows
  `N tracker requests blocked` only when the count is greater than zero
  (counts intercepted non-main-frame tracker requests for the current
  session; resets on restart).
- **Repaint scheduler**: a dedicated `fenovia-repaint` thread uses a
  condvar/deadline queue and wakes the winit loop for egui animations; the
  liquid background requests ~60 fps repaints unless `FENOVIA_STILL` is
  set to a truthy value (`0`, `false`, `no`, `off`, empty are false) or the
  window is minimized.
- **Focus and IME plumbing**: active-tab focus sync with window focus,
  winit keyboard routing between shortcuts/egui/Servo, and IME
  `Preedit`/`Commit`/`Disabled` mapping to Servo composition/commit/
  dismissed events.
- **Unit tests**: 42 tests across `storage.rs` (8), `url_util.rs` (13),
  `downloads.rs` (10), and `shortcuts.rs` (11).
- **Headless Xvfb smoke helper** (`scripts/smoke-xvfb.sh`): launches a
  release build under `xvfb-run` with a throwaway config dir,
  `FENOVIA_STILL=1`, and software GL, waits for the Fenovia window via
  `xdotool`, captures the root window with ImageMagick `import`, and prints
  any non-empty Fenovia log. Requires `xvfb-run`, `xdotool`, and `import`.
  Fresh captures are in `docs/native-1.1.0-newtab.png` and
  `docs/native-1.1.0-settings.png` (1280×800 under llvmpipe, empty log).
- **Filename handling**: percent-decoding before sanitization, control/
  path character replacement, 120-char truncation preserving short
  extensions, and Windows reserved device names prefixed with `_`.
- **Windows/Unix state handling**: atomic temp-sibling JSON writes with
  `create_new`, `sync_all`, and rename; temp files are mode `0600` on Unix;
  corrupt JSON is backed up once to `state.json.corrupt` before falling
  back to defaults. Path resolution honors `$XDG_CONFIG_HOME`, then
  `$HOME/.config`.

### Changed

- **Modularization**: `main.rs` now delegates persistence to `storage.rs`,
  address/search/filename logic to `url_util.rs`, downloads to
  `downloads.rs`, and shortcut mapping to `shortcuts.rs`; the tests above
  cover those modules.
- **Rendering**: Servo paints the active WebView into an offscreen GL
  context and egui blits it under the chrome via a `PaintCallback`; the
  liquid field is the design's WebGL shader ported to a glow callback.
  WebViews repaint only on dirty frames/size changes and only the active
  tab is drawn each frame.
- **Persistence**: state writes are atomic and validated; download records,
  session, active index, closed tabs, provenance, search engine, shield
  toggles, and restore-tabs setting are saved with schema defaults for
  older state files. Provenance stays capped at 300 and records are
  deduplicated against the newest entry (ignoring fragments).
- **Downloads**: replaced ad hoc fetching with the threaded manager;
  known download extensions still trigger it, and Ctrl+S
  (`Command::DownloadCurrent`) still saves the current web tab's raw URL
  response (no JavaScript rendering, no shared cookies/auth) before
  opening the Downloads page.
- **Visual design**: the pixel-for-pixel native port from the previous
  cycle is retained — full dark/light token set, Outfit 400/500/600/700,
  0.45 s sliding blob tab with ears, omni focus glow and 0.8 s loading
  sweep, 270 px floating menu/shield glass pops and a dynamic-width find
  popup (~218 px + hit text), new-tab hero with
  clamp wordmark/date/search/dials, custom checkboxes/selects, <700 px
  responsive rules, and SVGs traced from `ui/index.html`.

### Fixed

- **Liquid shader GLSL dialect**: vertex/fragment shaders are now
  `#version 150 core` (`in`, explicit `out vec4 frag_color`) instead of
  WebGL-style `attribute`/`precision mediump`/`gl_FragColor`, which failed
  to compile in Servo/surfman's OpenGL 3.2 core context; the liquid
  background now renders under Xvfb/llvmpipe (revealed by the headless
  screenshot smoke test).
- **Internal page click/mouse routing**: clicks and hover on native pages
  no longer leak to WebViews or get stuck behind stale coordinates.
- **Address bar focus and dirty state**: Ctrl+L / Alt+L focuses and fully
  selects the current URL (egui `TextEditState` cursor range) so typing
  replaces it; typing marks the field dirty, and blur/escape reverts to the
  active tab's URL or internal address instead of leaving stale text.
- **Find bar focus/Enter/click capture**: focusing the find input and
  submitting with Enter work without losing focus to the page or chrome.
- **Escape routing**: Escape dismisses open menu/shield/find/focus states
  and returns focus to the active WebView; when appropriate (no overlays,
  egui not owning keyboard), Escape is forwarded to the page.
- **HTTPS upgrade bypass**: upgrade now explicitly skips localhost,
  loopback/private IPv4, `::1`, `.local`, and `.localhost`; private input
  still normalizes to `http://` instead of being rewritten.
- **Mouse release tracking**: a mouse button pressed in a page is released
  against the same WebView/button even if the cursor moved over chrome
  before release.
- **Hover states stuck on chrome**: cursor moves always feed egui so
  chrome hover states clear when moving into the page, while page moves
  still reach Servo when outside chrome/popups.
- **Hidden/background WebView navigation pollution**: URL-change
  notifications from tabs that are no longer `Page::Web` (or unknown IDs)
  are ignored, preventing hidden WebViews from overwriting state/history.
- **Double provenance records**: consecutive identical provenance URLs
  (ignoring fragments) are skipped; a navigation path records provenance
  once.
- **Stale restored focus**: session restore resets focus/search/popup
  flags so a restored tab does not inherit stale focus requests.
- **Cancel/remove races**: download finalization re-checks record
  existence and cancellation state before renaming, cleans up `.part`
  files, and removes cancel flags, so a cancel or remove racing completion
  cannot publish a file or leak a cancellation entry.
- **Chrome borrow panics**: chrome state is snapshotted per frame and
  commands applied after drawing, avoiding mutable borrow conflicts while
  handling clicks.

### Known limits in this release

The prioritized plan for these is in
[`docs/UPGRADES.md`](docs/UPGRADES.md). In short: background WebViews stay
alive; the full-window liquid shader runs at ~60 fps under opaque content;
cookie blocking is JS-only; tracker blocking is a static list limited to
non-main-frame WebView loads with an empty 200 response; HTTPS upgrade is
limited to in-window navigation with no fallback; downloads do not share
cookies/auth or handle `Content-Disposition`; no single-instance lock,
suggestions, favicons (letter avatars), native context/drag-drop menus,
reader mode, private mode, per-site permissions, extensions, print, crash
error page, or enhanced accessibility; find is limited; IME/touch
gesture support is minimal; and no CI workflow is wired yet (Xvfb
screenshots are a manual smoke script).

## Unreleased / Next

No unreleased code changes are recorded here. Planned work is tracked with
problems, designs, files, risk, and impact in
[`docs/UPGRADES.md`](docs/UPGRADES.md).

## 1.0.2 — 2026-12-21 (design fidelity)

Phantom compared against his frames: "It doesn't look like this at
all why, fix it now." He was right — the native port had flattened
his design. Fixed against his screenshots:

- Liquid background: vivid blue/violet/teal fields + cyan rim, clipped
  to the content area (native approximation of his WebGL shader).
- Logo: his exact paths, smooth gradient stroke with glow.
- Glass search pill with icon, filled glass dials, 200px tab with
  close at right, window controls, dark chrome over the liquid.

## 1.0.1 — 2026-12-21 (Phantom's design restored)

Phantom: "Remove resident, keep engined and I need my design now."
He was right — the Resident panel was Friday's addition, from a design
he had already rejected.

- Resident panel, button, dial UI, branching/provenance UI removed.
- His design restored exactly: his icon paths, search + star inside
  the address pill, his nine menu items, his shield rows, his settings
  rows, floating glass popups, left-aligned page cards.
- Engine kept: Servo embedding, shield gating, downloads, session
  restore, zoom, persistence, packaging.

## 1.0.0 — 2026-12-21 (complete)

Phantom: "Complete it fully." Every gap named at 0.4.0 closed.

- **Shield that gates**: tracker requests intercepted at the network
  layer (40+ tracker hosts, counted live in the shield panel — proven:
  3 blocked on the tracker test page), page cookie writes blocked by
  user script, HTTP upgraded to HTTPS. Toggles persist.
- **Downloads for real**: download links and "Download this page" fetch
  to ~/Downloads with records (name, size, status, path) on
  fenovia://downloads. Proven: dummy.pdf, 13,264 bytes, complete.
- **Resident panel**: autonomy dial (off/shadow/live, persisted),
  provenance card, summarize page from its own text, ask the Resident
  (answers from page text; shadow holds actions, live lands them,
  off refuses), branch tab.
- **Branching tabs**: Alt+B forks the tab, recorded in provenance.
- **Provenance**: every page recorded (host, URL, verdict UNJUDGED,
  branch parent, time) at fenovia://provenance.
- **Session restore**, loading indicator, zoom (Ctrl++/−), menu/shield/
  find as panels.
- **Packaging**: flake.nix (Nix package + app + dev shell, for the
  Verdvia ISO), desktop entry, icon, install.sh.

Still outside this repo, honestly: the ISO itself (Verdvia Build 039)
must include the flake package; the Resident here answers from page
text locally until it is wired to Verdvia's Resident service in-system.

## 0.4.0 — 2026-12-21 (native chrome)

A real browser, all Rust. Phantom: "I need real browser okay not bullshit."

- Liquid-glass chrome rebuilt native in egui over the embedded Servo
  engine: tab strip with gradient F mark, back/forward/reload/home,
  address pill with bookmark star, bookmarks bar, history/downloads/
  shield/menu, find in page, dark/light themes.
- Internal pages native: new tab (logo, clock, search, shortcut dials
  over liquid background), settings, history, bookmarks, downloads, about.
- Persistence: bookmarks, history, theme, bookmarks-bar visibility in
  ~/.config/fenovia/state.json.
- Proven by synthetic input in the real window: typed example.org in the
  address bar, Enter navigated, tab title updated, history persisted;
  new-tab button opens tabs; page links click through.
- Python host deleted. `ui/index.html` remains as the design source.

## 0.3.0 — 2026-12-21 (native build, milestone 1)

The Rust native build Phantom ordered. Engine compiled from source on
the VM; no OOM, lld link.

- `shell/` — native Rust crate embedding Servo 0.9 in-process
  (`servo` crate from crates.io): winit window, full input to the engine
  (mouse click/move, wheel, keyboard, resize), Alt+arrows back/forward,
  Ctrl+R reload, page title in the window.
- Proven interactive, not a viewer: servo.org loaded in the native
  window, synthetic click on "Download" navigated to
  servo.org/download/ inside Fenovia (docs/native.png).
- Next milestone: the liquid-glass chrome (tabs, address bar, bookmarks
  bar, shield) rebuilt native on this window; the Python host retires.

## 0.2.0 — 2026-12-21

Phantom's interface replaces the 0.1.0 shell UI — his call, same night.

- Adopted the liquid-glass UI he supplied: top tabs with sliding highlight,
  animated WebGL background, glass panels, bookmarks bar, menu, privacy
  shield, find in page, dark/light themes, gradient F mark.
- Wired to Servo for real: `fenovia.py` is now the local host — serves the
  interface, renders web pages through pinned Servo v0.9.0 across the
  process boundary (cached), and opens the Fenovia window in Servo itself.
- Servo-compatibility fixes that keep the look exact: icons and logo inlined
  with presentation attributes (Servo ignores CSS/`currentColor` in SVG).
- Proven in-UI: new tab page and servo.org rendered inside the interface,
  screenshots captured from Servo itself.

## 0.1.0 — 2026-12-21

First build, on the Verdvia build VM (not the pre-flight PC).

- Fenovia shell: header with branch identity and autonomy dial, address
  bar with provenance pill, Servo-rendered page surface, Resident panel,
  status line.
- Servo v0.9.0 engine integration across a process boundary, pinned and
  checksum-verified (`scripts/fetch-servo.sh`).
- `fenovia://home` start page, rendered by Servo like any other page.
- Provenance record per page: source, scheme, fetch time, engine, render
  time; verdict starts `UNJUDGED`.
- Back/forward history; bare words in the address bar become a search.
