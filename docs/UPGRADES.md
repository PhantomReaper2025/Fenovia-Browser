# Fenovia upgrades and roadmap

> Unreleased candidate patch: P0.4 now requires explicit HTTP fallback consent and never offers it on certificate errors. P1.1 cookie lookup landed in later main-branch code; the candidate now blocks insecure/credential-bearing redirects and destination clobbering (still no page-initiated downloads or Content-Disposition). P1.3 ranking and native address-bar popup are implemented; GUI smoke pending. P1.8 now has profile locking, but not URL handoff. P0.6 adds a lightweight core CI gate. Full native release build and 94 application tests pass; graphical verification is still pending; the historical 1.3.0 implementation/evidence below is retained as such.

Status for release **1.3.0** (2026-12-24). P0.1 (background WebView
throttling) and P0.2 (liquid background cost) are implemented in 1.1.1
(and unchanged since). P0.3 (request filters, user lists, cookie
hardening) is implemented in 1.2.0 in the engine-limited form described
below. P0.4 (HTTPS-first navigations with fallback) is implemented in
1.3.0 in the engine-limited form described below, and P0.5 (error pages
and crash recovery) is implemented in 1.3.0 via the synthetic crash hook
described below (the real panic path was not forced). All other items
below are **not yet fully implemented**. This is a prioritized
engineering roadmap, not a feature claim. Items are ordered P0 (do first)
through P3 (longer term); each lists the problem, a proposed design,
likely files, risk/effort, and expected impact. Designs are proposals and
must be checked against the Servo 0.9 API actually available at
implementation time. Scope note: in this roadmap order, the next P0 items
after P0.3 were P0.4 and P0.5; address-bar suggestions is P1.3 and was
not part of the 1.3.0 wave.

Current architecture and exact behavior are documented in
[ARCHITECTURE.md](ARCHITECTURE.md); released changes are in
[CHANGELOG.md](../CHANGELOG.md); project overview is in
[README.md](../README.md).

## P0 — Correctness, resource use, core privacy

### P0.1 Background WebView throttling and suspension

- **Status:** Implemented in 1.1.1 (partial).
- **Implemented in 1.1.1:** `Tab.focused` and `Tab.shown` are tracked
  separately (Servo defaults `true, true`), and `AppState.occluded` is fed
  by `WindowEvent::Occluded`; suspended means
  `occluded || window.is_minimized() == Some(true)`.
  `sync_webview_focus` shows/focuses only the active `Page::Web` tab when
  not suspended, hiding hidden tabs and WebViews behind internal/NewTab
  pages, calling `WebView::show()`/`hide()` and `set_focused()` only on
  state changes, marking `needs_paint` and redrawing when a tab becomes
  shown; it runs on new tab, navigation, activation, close, load-status,
  focus, occlusion, resize, and startup. `Delegate::notify_new_frame_ready`
  accepts only frames for the active `Page::Web` tab that is shown and not
  suspended; accepted frames coalesce into `needs_paint` + redraw, while
  others are counted ignored without paint state or redraw. `Occluded` is
  forwarded to egui without forcing redraws while occluded. `FENOVIA_STATS`
  (truthy; unset silent) prints `frames_drawn`, `frames_painted`,
  `frames_ready_active`, and `frames_ready_ignored` to stderr every 5 s.
  Still-mode loading sweeps get a one-shot repaint to settle.
- **What remains:** Servo 0.9 has no full suspend API; `hide()` only marks
  hidden in paint/script, stopping CSS animations/`requestAnimationFrame`
  and making `animating()` false while timers throttle to a ~1 Hz minimum,
  so network and ≥1 Hz timers continue. The active WebView keeps running
  while the window is visible but unfocused; occlusion notifications are
  platform/window-manager dependent; there is no per-tab frame budget or
  reduced-motion/power-saver mode; hardware GPU/battery measurement remains
  P0.7/CI work.
- **Evidence (1.1.1):** Paired A/B (baseline rebuilt from `cec179a` vs
  final, alternating, 2 reps, 4 s settle/10 s window, shared 2-vCPU
  llvmpipe): `eight_liquid` 60.78 → 27.49 CPU ms/frame (-54.8%) and 18.55
  → 38.89 fps (+109.7%); `one_light_liquid` 48.82 → 27.73 ms/frame
  (-43.2%) and 14.75 → 26.39 fps (+79.0%); `eight_still` 0.723 cores /
  12.54 fps → 0 cores / 0 frames and `newtab_still` 0.746 cores / 9.45 fps
  → 0 cores / 0 frames; all still configs 0.0000 cores in 3/3 unpaired
  reps. Diagnostic example before/after: `eight_still` active=224/
  ignored=1568 and active=192/ignored=1344 vs 0 frames drawn/0 CPU idle.
  Caveats: shared-host load drift made the unpaired 6-config matrix noisy
  (e.g. `one_light_liquid` mean -12.8%, median +22%); the free-running loop
  saturates ~one core on this oversubscribed host; no hardware GPU data.
- **Problem:** Every tab keeps a live Servo WebView. Background tabs keep
  animating, running timers, and loading; `notify_new_frame_ready` sets
  `needs_paint` and requests a window redraw without checking whether the
  WebView is active. CPU, GPU, memory, and battery cost grows with tab
  count.
- **Proposed design:** On activation change, tell inactive WebViews to
  suspend or hide (evaluate `WebView::hide()`/`show()` or equivalent in
  Servo 0.9), and ignore or coalesce frame-ready redraw requests from
  non-active tabs. Pause animation loops/timers where the engine permits;
  keep the tab's last rendered surface or repaint it once on activation.
  Re-show and repaint before switching focus. Add instrumentation counting
  frames requested/painted per tab.
- **Files:** `shell/src/main.rs` (`Tab`, `AppState`, `sync_webview_focus`,
  `Delegate::notify_new_frame_ready`, `draw` stats and sweep one-shot,
  `window_event` `Occluded`/`Resized`), `docs/ARCHITECTURE.md` after
  implementation.
- **Risk / effort:** Medium (M): requires verifying Servo 0.9 hide/suspend
  behavior and avoiding blank or stale frames on reselect; low risk to
  on-disk state.
- **Expected impact:** High: major reduction in idle CPU/GPU and memory
  pressure with many tabs; fewer spurious redraws.

### P0.2 Reduce idle GPU cost of the liquid background

- **Status:** Implemented in 1.1.1 (partial).
- **Implemented in 1.1.1:** `liquid::paint` keeps the full-window
  `PaintCallback`, viewport, and uniforms but scissor-clips fragments to
  `visible ∩ clip_rect` with `gl.scissor`, restoring
  `info.clip_rect_in_pixels()` after drawing, skipping empty
  intersections, and falling back to full viewport if the callback viewport
  is not full screen. On an active `Page::Web` the visible rect is the top
  chrome band (52 px strip + 56 px toolbar + optional 33 px marks) because
  the opaque WebView blit covers `content_rect`; NewTab/internal pages use
  the full rect. Continuous repaint requests compensate egui 0.34's
  `predicted_dt` subtraction by requesting
  `1/60 s + predicted_dt` (~16.67 ms effective) and are gated by
  `!still && !minimized && !occluded`. Shader math/uniforms are unchanged
  and output at any instant is identical. `FENOVIA_STATS` counts frames;
  still-mode sweeps get a one-shot repaint.
- **What remains:** No reduced-motion/power-saver mode, no cached offscreen
  texture refresh-on-change scheme, and full-window liquid on
  NewTab/internal pages intentionally keeps full-screen fragment work.
  Hardware GPU fragment-cost/battery measurement remains P0.7/CI work; no
  per-tab frame budget.
- **Evidence (1.1.1):** Pixel proof at 1280×800 (`FENOVIA_STILL=1`,
  Xvfb/llvmpipe): baseline → 1.1.1 Settings AE=0 and identical sha256
  (`34c26fde...aefc`); Web differs only in the 357×2 y97–98 frozen sweep
  strip (714 px); NewTab only in the 186×13 clock/date rect at x547 y455.
  P0.1 reference → P0.2 Settings/Web AE=0 exact and NewTab only the clock
  rect, so P0.2 is pixel-identical. Paired A/B: `eight_liquid` CPU/rendered
  frame 60.78 → 27.49 ms (-54.8%), fps 18.55 → 38.89 (+109.7%);
  `one_light_liquid` 48.82 → 27.73 ms (-43.2%), fps 14.75 → 26.39
  (+79.0%); `newtab_liquid` full-screen 79.22 → 79.87 ms/frame (+0.8%,
  unchanged by design), cores 0.709 → 0.667 (-5.9%); still `newtab` 0.746
  → 0 cores. Caveats: 2-vCPU oversubscribed software GL, 2 reps, load
  drift; no hardware GPU/battery measurement; full 6-config matrix not
  overclaimed (`one_light_liquid` mean -12.8% but median +22%).
- **Problem:** The GLSL liquid shader is drawn over the full window every
  16 ms while visible and not frozen, even when an opaque WebView covers
  most or all of it. `FENOVIA_STILL` and minimization are the only gates.
  This burns GPU/battery whenever a window is open.
- **Proposed design:** Paint the liquid only where chrome is translucent
  or exposed (or cache the shader into an offscreen texture and refresh it
  only when time/pointer/theme changes); detect when the active WebView
  covers the content area and pause the 16 ms request unless an animation
  (tab blob, sweep, popup, focus fade) is active; add a reduced-motion /
  power-saver mode; measure GPU and frame time before/after using P0.7.
- **Files:** `shell/src/liquid.rs`, `shell/src/main.rs` (`draw`, liquid
  visible rect, repaint scheduling, stats), `shell/src/theme.rs`.
- **Risk / effort:** Medium (M): clipping/scissor handling across egui
  layers and cached textures must preserve the design exactly; verify at
  multiple DPRs and resize.
- **Expected impact:** High: large idle GPU/battery improvement and lower
  fan/noise with a large on-screen page.

### P0.3 Network-level cookie blocking and broader tracker/adblock lists

- **Status:** Implemented in 1.2.0 (partial — engine-limited).
- **Implemented in 1.2.0:** New `shell/src/filters.rs` (17 unit tests)
  with a curated bundled list of 90 unique domains (all 56 prior tracker
  hosts plus 34 curated ad/analytics/social-pixel domains including
  `adform.net`, `adsafeprotected.com`, `bat.bing.com`, `ct.pinterest.com`,
  `tr.snapchat.com`, `cdn.branch.io`), an ABP/uBO-compatible rule subset
  (comments, hosts-file conversion, `||`/`^`/`*`/`|` anchors, literal
  substrings, DP matcher without regex, resource-type and third/first-party
  options, `domain=` include/exclude, `@@` exceptions, skipped/counted
  regex and cosmetic rules), and a user list loaded from
  `$XDG_CONFIG_HOME/fenovia/filters.txt` (fallback
  `$HOME/.config/fenovia/filters.txt`; missing silent, read errors/skipped
  rules logged once, edits need a restart). Requests are filtered in
  `WebViewDelegate::load_web_resource` (source `"webview"`; documents,
  frames, scripts/workers, styles, images, fonts, media, XHR/fetch, WS
  handshakes, prefetch/favicon, redirect re-fetch),
  `GlobalDelegate`/`ServoDelegate::load_web_resource` (source `"global"`;
  beacons, CSP reports, service-worker-originated loads without WebView
  attribution), and `WebViewDelegate::request_navigation` (source
  `"navigation"`; script/iframe navigations are `deny()`ed). Matches are
  cancelled via `load.intercept(WebResourceResponse::new(url)).cancel()`
  (network error / `Load cancelled`, not empty 200); `url_util.rs` tracker
  hosts were removed; `content-security-policy = "0.9"` is a direct dep for
  `Destination` mapping. Blocked requests log only with
  `FENOVIA_SHIELD_LOG` truthy (`[fenovia] shield block source=... host=...
  type=... rule=...`); the session counter increments per matching callback.
  Cookie hardening rewrites `COOKIE_SHIELD_SCRIPT` to expire existing
  readable `document.cookie` names for `/` and the current directory before
  overriding the getter/setter, and `apply_shield` calls
  `servo.site_data_manager().clear_cookies(None)` (public+private jars)
  when the cookie shield transitions off→on (startup or toggle), then adds
  the `UserScript`; disabling removes it.
- **Evidence (1.2.0):** Fixed local proxy/CONNECT+CA fixture (no external
  network, 4-rule user list including a beacon rule): distinct
  server-confirmed blocked resources **5 → 14** (+9, +180%): old 5 + new
  curated 6 + user-list 2 (`userblock.test`, `allow-me.test/blocked.js`) +
  beacon 1 (`beacon-tracker.test`). Exception `allow-me.test/ok.js`,
  allowed controls `page.test/app.js`, `not-a-tracker.test/ok.png`, and
  redirect initial `/redir-pixel` reached the server. The redirect target
  `ct.pinterest.com/redirected.png` **still leaked** (see below). With
  `FENOVIA_SHIELD_LOG=1` there were **26** callback log lines = 25
  `webview` + 1 `global` (21 Script + 4 Image + 1 XmlHttpRequest) for the
  14 distinct blocked resources due to parser-prefetch duplication (first
  GA script single, 12 later resources ×2, beacon ×1); the counter counts
  per callback (old-5 baseline equivalent inferred as 9, not logged) and is
  not claimed to read 15. Script navigation to `adform.net/landing.html`
  was denied (`source=navigation`, title stayed `Nav Fixture — Fenovia`);
  direct main-frame `adform.net/landing.html` was cancelled (`source=webview`,
  server 0 requests, title `adform.net — Fenovia`). Cookies: baseline
  `/cookie-check.png` sent `Cookie: netcookie=1`; after, no Cookie header
  (readable Set-Cookie cleared at document start, jscookie never set);
  supplemental `HttpOnly` cookie `onlyhttp=1` still sent. Settings/Web
  smoke captures AE=0 with identical sha256 to baseline; NewTab differs
  only in the clock/date rect; interaction pass clean; 58 unit tests
  passed, 0 warnings.
- **What remains / residual limitations:** Servo 0.9 exposes no public HTTP
  Cookie/Set-Cookie policy/hook, no third-party cookie preference, and no
  response interception; `document.cookie` uses the engine jar with
  `NonHTTP`, and the only cookie pref is `dom_cookiestore_enabled`. True
  per-request HTTP cookie blocking requires patching Servo. So HttpOnly
  cookies persist, XHR/Set-Cookie cookies after the document script ran are
  not cleared, existing documents need reload, and `clear_cookies(None)` is
  only observable via the in-memory jar (cross-process persistence not
  observed). Redirect target URLs cannot be matched: Servo 0.9's
  `http_redirect_fetch` re-enters `main_fetch` and invokes the interceptor
  but builds `WebResourceRequest.url` from `Request::url()`
  (`servo-net-traits/request.rs:939-941`, `url_list.first()`) instead of
  `current_url()`, so a followed redirect callback reports the original URL
  with `is_redirect=true`; **upstream patch suggestion:** use
  `request.current_url()` in `request_interceptor.rs:35` (or expose the
  redirect target through the embed API), which would let rules match
  redirect targets instead of only a blunt `is_redirect` block-all.
  Parser speculative prefetch (`servoparser/prefetch.rs`, after the first
  `</script>`) causes duplicate interception callbacks for the same
  resource with no request id/initiator to dedupe, so the counter remains
  per-callback. Also: no Public Suffix List, regex/cosmetic rules skipped,
  list edits require restart, WebSocket filtering covers only the
  handshake, downloads bypass filters, service-worker loads (disabled by
  default) have no first-party attribution, no request body/initiator/
  request id or request modification, and cancelling classic scripts can
  emit Servo engine/console errors.
- **Problem (pre-1.2.0):** Cookie blocking was a `document.cookie`
  UserScript that did not clear existing cookies or block HTTP `Set-Cookie`,
  and only affected documents created while enabled. Tracker blocking was a
  static host/suffix list in `url_util.rs` applied only to non-main-frame
  `load_web_resource` calls, missed service workers and other non-WebView
  loads, and returned an empty 200 that some pages may misinterpret. Users
  could not add/update filter lists.
- **Original proposed design:** Move cookie policy to Servo's network/cookie
  layer if the embedded API exposes a cookie policy or storage access hook;
  otherwise extend the content-manager script to clear readable cookies
  and document the limitation. Add a dedicated filter module evaluating
  domain/URL patterns (ABP/uBO-compatible subset with allow/block,
  third-party, resource-type matching) on every request path available in
  Servo, bundle a curated offline list and support a user list file; decide
  explicit block semantics and keep a counter with per-site diagnostics.
  Add unit tests for parser/matcher.
- **Files (implemented):** `shell/src/filters.rs` (new),
  `shell/src/main.rs` (`AppState.filters`, `COOKIE_SHIELD_SCRIPT`,
  `apply_shield`, `handle_web_resource`, `GlobalDelegate`,
  `WebViewDelegate::load_web_resource`/`request_navigation`,
  `record_filter_block`, `resource_type_for`), `shell/src/url_util.rs`
  (removed tracker hosts), `shell/Cargo.toml`/`shell/Cargo.lock`
  (`content-security-policy = "0.9"` direct dep), plus docs (`README.md`,
  `docs/ARCHITECTURE.md`, `CHANGELOG.md`). No UI/design or persisted-schema
  changes.
- **Risk / effort:** High (L): depends on Servo 0.9 cookie/network hooks;
  false positives can break sites; parsing/filter performance matters.
- **Expected impact:** High: real privacy protection for cookies and
  trackers across all supported loads; user-extensible blocking. Residual
  gaps are narrowed to the engine limitations above.

### P0.4 HTTPS-first for all navigations with fallback

- **Status:** Implemented in 1.3.0 (partial — engine-limited).
- **Implemented in 1.3.0:**
  - `shell/src/url_util.rs`: `SecureTarget { url, upgraded }`,
    `navigation_host_key`, and
    `secure_navigation_target(url, shield_https, downgraded_hosts)`.
    Only `http` is upgraded when the HTTPS shield is on (shield off and
    non-http/https unchanged); `is_local_host` skips localhost/loopback/
    private IPv4/`::1`/`.local`/`.localhost`; per-session downgraded host
    keys are respected; an upgrade changes the scheme to `https`, drops
    an explicit `:80`, and preserves non-80 ports, path, query, and
    fragment. 6 new tests (url_util total 18).
  - `shell/src/main.rs`: the shared policy is applied in `new_tab` (CLI
    startup URLs, restored-session tabs, reopened closed tabs) and
    `navigate_active` (address bar, new-tab dials, bookmarks, history,
    Home/OpenPage, and the preliminary download-URL upgrade check/start).
    Session-only `https_downgraded: RefCell<HashSet<String>>` plus
    per-tab `https_fallback: Option<HttpsFallback>` and
    `fallback_in_progress` track downgrades and the one-shot attempt.
  - One-shot HTTPS→HTTP fallback fires on exact Servo error titles at
    `LoadStatus::Complete`
    (`page_error::from_servo_error_title`: `Error loading page` /
    `Certificate error`); `LoadStatus::Stopped` is not used because
    failures emit Started/URL/title/HeadParsed/Complete, and
    `notify_page_title_changed` skips error titles. If an upgraded HTTPS
    URL fails and its normalized host key is not yet downgraded: record
    the host in the session downgrade set, clear the fallback, set the
    tab URL/title to the original HTTP URL, rewrite the newest history
    entry from the failed HTTPS URL to the original HTTP URL with a
    host-placeholder title, kick the sweep, and
    `webview.load(original_http)`. Subsequent navigations to that host
    use HTTP directly for the rest of the session. A second failure
    yields the native `HttpsFallbackFailed` card and no loop.
    History/provenance/session save are updated. Downgrade is surfaced
    only by the existing address bar showing `http://...`; no new UI
    chrome/badge was added. Direct un-upgraded HTTPS failures produce
    Load/Certificate native errors without fallback. A guard ignores
    stale initial `about:blank` callbacks racing an address-bar
    navigation so fallback metadata is not cleared and blank URLs do not
    overwrite the pending navigation.
- **Evidence (1.3.0):** Fixed local proxy/CONNECT+CA fixture
  (`/tmp/fenovia-p04`, fixed pages, no external network):
  - App-controlled HTTPS coverage baseline **0/2** (CLI
    `http://page.test/secure.html` HTTP:80 `tls=false`; restored session
    HTTP:80 `tls=false`) → after **2/2 HTTPS:443 `tls=true`** with state
    session `https://...`. Address bar was already 1/1 HTTPS both.
  - Local exclusions: CLI `http://127.0.0.1:8765/light.html` and address
    bar `http://localhost:8765/light.html` stayed HTTP direct in both
    (no proxy/upgrade; titles `Light`). Unit tests cover
    localhost/loopback/private IPv4/`::1`/`.local`/`.localhost` and
    port 80 vs 8080 plus downgraded hosts.
  - Fallback: baseline `http://tlsfail.test/fallback.html` upgraded to
    HTTPS and failed (2× CONNECT :443), had no HTTP fallback and no
    `/fallback.html` GET, title `Error loading page — Fenovia`. After:
    2× CONNECT :443 `tls=true` (Servo retry) then 1× CONNECT :80 +
    HTTP GET `/fallback.html`, title `Fallback Page — Fenovia`, address
    bar/state `http://tlsfail.test/fallback.html`, no loop. Then
    `http://tlsfail.test/second.html` in the same session went directly
    over HTTP GET; `tlsfail:443` CONNECT count stayed 2→2 (**delta 0**),
    title `Second Page — Fenovia`. Fresh CLI and session-restore
    fallback passed the same 2× :443 + 1× :80 + HTTP GET.
  - Both-fail: `http://bad.test/fail.html` did 2× CONNECT :443 + 2×
    CONNECT :80 (bounded, no loop) and showed the native card message
    `The secure connection failed and the HTTP fallback also failed.`
    Baseline did 2× :80 only with a raw error.
  - Smoke: fresh config logs 0 bytes at 1280×800; Settings/Web AE=0
    exact (`34c26fde…8aefc`, `75fb9640…02e02`), NewTab only clock/date
    rect (1142 px, bbox x546–733 y455–467); interaction script rc=0.
- **What remains / engine-limited gaps:**
  - In-page JS navigation: after the initial document upgrades HTTPS,
    script navigation to `http://page.test/secure.html` stayed HTTP:80
    `tls=false`. Servo 0.9 has no safe delegate/policy hook for in-page
    navigations (cancel+load risks a pending-navigation wedge;
    `request_navigation` lacks frame/method info; global
    `network_enforce_tls_enabled` breaks local/private exclusions and
    lacks fallback).
  - Iframe: after a top-level HTTPS document, child
    `http://page.test/frame-child.html` was not requested; Servo showed
    `Blocked as mixed content` (baseline loaded the child over HTTP).
  - POST/non-GET forms: an HTTP POST action still went HTTP:80
    (`field=post-value`); form bodies/API limits prevent upgrading.
  - Redirect hops/subresources cannot be upgraded with real embedder
    hooks (Servo reports the original URL on redirects and exposes no
    mutation/redirect hook).
  - The address bar is the only downgrade indicator (no new UI chrome),
    and the downgrade set is session-only. Error-triggered fallback
    relies on exact Servo error titles.
- **Problem (pre-1.3.0):** The Upgrade to HTTPS shield rewrote only
  inside `navigate_active` (address bar, bookmarks, internal links that
  call the same command). CLI startup URLs, in-page link navigation,
  redirects, and restored HTTP tabs were not upgraded. Local/private
  bypasses were correct, but there was no fallback when HTTPS failed, and
  no visible state when an upgrade happened or failed.
- **Original proposed design:** Extract a shared
  `secure_navigation_target(url, settings)` policy in `url_util.rs` and
  call it from CLI startup, session restore, in-window navigation, and
  any delegate redirect hook Servo exposes. Keep
  localhost/loopback/private IPv4/`::1`/`.local`/`.localhost` exclusions.
  On HTTPS connect/TLS failure, offer or perform a one-shot HTTP fallback
  (bounded to avoid loops), record the downgrade choice per host for the
  session, and surface it in the address bar or shield popup. Add tests
  for exclusions, port handling, and fallback state.
- **Files (implemented):** `shell/src/url_util.rs`,
  `shell/src/main.rs` (`new_tab`, `navigate_active`, `secure_target`,
  `HttpsFallback`, `handle_servo_load_error`,
  `notify_load_status_changed`, `notify_url_changed`,
  `sync_chrome_location`), docs (`docs/ARCHITECTURE.md`, `README.md`,
  `CHANGELOG.md`, this file). No persisted-state schema change.
- **Risk / effort:** Medium-high (M/L): redirect interception depends on
  Servo APIs; fallback logic must not create loops or downgrade silently.
- **Expected impact:** High: consistent HTTPS-first behavior for every
  entry point, with predictable recovery for HTTPS-only-broken hosts.

### P0.5 Error pages and crash recovery

- **Status:** Implemented in 1.3.0 (synthetic crash hook; real panic
  path not forced).
- **Implemented in 1.3.0:**
  - New `shell/src/page_error.rs` (5 unit tests): `ErrorKind { Load,
    Certificate, HttpsFallbackFailed, Crash }`, `PageError { url,
    retry_url, kind, detail }`, constructors `load`, `certificate`,
    `https_fallback_failed`, `crash`,
    `from_servo_error_title` (exact `Error loading page` /
    `Certificate error` titles from Servo's built-in error HTML),
    headings/messages/action labels (`Retry` for load/cert/fallback,
    `Reload` for crash), and crash-detail sanitization (control chars/
    newlines collapsed to spaces, trimmed, `None` if empty, 160-char cap
    plus `…`). Total suite 69 tests.
  - Native error page in the content rect using the existing glass-card/
    pill design language (`glass_surface` card, heading, URL, wrapped
    message, violet Retry/Reload pill, Back pill disabled when the
    WebView cannot go back). No chrome/toolbar changes. `Tab.error:
    Option<PageError>`; when active, the WebView is hidden/unfocused via
    `sync_webview_focus`, frame-ready is ignored, egui owns mouse/
    keyboard/IME/wheel routing via `active_web_content()`, the liquid
    shader runs full-screen (scissor only on actual WebView content), and
    the draw branch skips `paint_webview`.
  - `Command::ErrorRetry` / `Command::ErrorBack`: Retry clears
    error/fallback state, applies the shared HTTPS-first policy to
    `retry_url`, and loads it; Back clears the error and calls
    `go_back(1)` only if `can_go_back` (disabled otherwise, no-op).
    Browser Back/Reload/HardReload route to error actions while an error
    is active; Forward is ignored; find/zoom are gated off the hidden
    WebView.
  - Crash: `notify_crashed` now sets a native
    `PageError::crash(tab.url, tab.url, reason)` (`Page crashed`
    heading, `Reload` label, sanitized detail), hides the WebView, saves
    the session, and updates the window title. Reload/Retry clears the
    error and loads the URL; the WebView handle remains valid and
    `reload()`/`load()` recover (Servo replaces the pipeline and loads
    `crash.html`, overridden by the native page).
  - Synthetic test hook `FENOVIA_TEST_ERROR` (OnceLock; same truthy
    parsing as other flags; case-insensitive `crash` → crash state, any
    other truthy value → load state). Injects once on the first Web
    `LoadStatus::Complete` via `test_error_injected`; consumed once so
    Retry/Reload loads the real page. Uses the same `PageError`/
    `draw_error_page` UI path. The synthetic crash sets the crash error
    UI directly and does **not** invoke `notify_crashed`; the real
    callback was audited/integrated against the same model.
- **Evidence (1.3.0):** Fixed local proxy fixture:
  - Native error pages: baseline `https://bad.test/fail.html` showed
    Servo raw plain-text `Error loading page — Fenovia`; after showed
    the native glass card, window title `This page couldn't be loaded —
    Fenovia`, heading/URL/message/buttons. Direct HTTPS error message:
    `The page could not be loaded. Check the address and your
    connection.`, Retry + disabled Back. Baseline had no actions.
  - Actions (xdotool coords ~Retry(387,532), Back(472,532),
    Reload(398,532)): disabled Back was a no-op (CONNECT stayed 2);
    Retry kept the error and CONNECT :443 went 2→4 (+2). History case:
    load `https://page.test/secure.html`, hit the bad.test error, click
    Back → returned `Secure Page — Fenovia` within 0.5 s, no extra
    page.test fetch, bad.test count stayed 2.
  - Synthetic hook: `FENOVIA_TEST_ERROR=load` on the local light page
    showed the native load card; Retry loaded real `Light — Fenovia`
    (2nd GET). `FENOVIA_TEST_ERROR=crash` showed heading `Page crashed`,
    URL, message `The page crashed while rendering. simulated renderer
    crash`, Reload + disabled Back; Reload loaded real `Light — Fenovia`
    (2nd GET). Hook consumed once; real `notify_crashed` not invoked.
  - Smoke: 0-byte logs, Settings/Web AE=0 exact, NewTab only clock/date
    rect, interaction script rc=0.
- **What remains / limitations:** Detection uses exact Servo built-in
  error titles at `LoadStatus::Complete` (heuristic; `Stopped` is not
  used because failures emit Started/URL/title/HeadParsed/Complete), so
  other failure titles may not produce the native state. The synthetic
  crash hook does not force a real renderer panic or invoke
  `notify_crashed`; the real callback path is integrated but only the
  synthetic UI path was exercised in the fixture. There is no crash
  stack/crash report UI, no session restore of error state, and no new
  chrome. Address-bar downgrade is surfaced only by the address bar;
  address-bar suggestions (P1.3) is not implemented.
- **Problem (pre-1.3.0):** Load/network failures had no dedicated UI,
  and `notify_crashed` only set the tab title to `Page crashed`. There
  was no retry/reload action, no recovery of the tab after a crash, and
  no error state in the content area.
- **Original proposed design:** Track per-tab error state from delegate
  load status/crash/error events (including main-frame network failures
  where Servo reports them). Draw a native error page in the content
  rect with the URL, concise error text, Retry/Reload, and Back actions;
  keep chrome and tabs usable. On crash, replace the tab's content with
  the error state and offer reload that recreates or reloads the WebView
  safely. Add a way to test synthetic error states.
- **Files (implemented):** `shell/src/page_error.rs` (new),
  `shell/src/main.rs` (`Tab.error`, `Command::ErrorRetry`/`ErrorBack`,
  `active_web_content`, `active_error`, `retry_active_error`,
  `back_from_error`, `handle_servo_load_error`, `notify_crashed`,
  `notify_load_status_changed`, `notify_url_changed`, `draw_error_page`,
  `test_error_mode`, `draw`, `sync_webview_focus`,
  `sync_chrome_location`), `shell/src/url_util.rs` (shared policy used by
  retry), docs (`docs/ARCHITECTURE.md`, `README.md`, `CHANGELOG.md`,
  this file). No UI chrome or persisted-schema change.
- **Risk / effort:** Medium (M): error event coverage varies by Servo
  API; avoid keeping stale WebViews or double-loading after retry.
- **Expected impact:** Medium-high: resilient behavior for offline,
  DNS/TLS, and crashed-tab cases; no more silent blank page.

### P0.6 Automated CI (fmt, clippy, tests) and Xvfb smoke/screenshot tests

- **Status:** Partially covered by a manual helper. `scripts/smoke-xvfb.sh`
  now launches a release build under `xvfb-run` with a throwaway config
  dir and `FENOVIA_STILL=1`, waits for the Fenovia window, captures a
  screenshot, and prints any non-empty stderr log; it was run manually for
  `docs/native-1.1.0-newtab.png` and `docs/native-1.1.0-settings.png`
  (filenames retain the 1.1.0 layout capture; the design is unchanged in
  1.1.1 and 1.2.0). CI automation, screenshot assertions, and interaction assertions
  (clicking shortcuts/typing) are not implemented.
- **Problem:** The 58 unit tests and the smoke helper are only run
  manually; there is no enforced formatting, linting, build, or CI smoke
  job. The helper checks only that a window appears, a screenshot is
  captured, and stderr is inspected — it has no pass/fail image comparison
  or interaction coverage, so the native UI and Servo integration can
  still regress without notice.
- **Proposed design:** Add a CI workflow (for example GitHub Actions or a
  Nix-based runner) that runs `cargo fmt --check`, `cargo clippy
  --all-targets -- -D warnings`, `cargo test --offline`, and a locked
  release build (with Nix caching where available). Extend the existing
  Linux Xvfb + software-GL smoke helper into a CI job that launches
  Fenovia with `FENOVIA_STILL=1` and deterministic state dir, waits for a
  window/first frame, captures a screenshot, and compares either exact or
  perceptual hashes against gold images; add interaction assertions
  (clicking shortcuts/typing), and upload artifacts on failure. Keep
  expensive Servo compile cached.
- **Files:** proposed `.github/workflows/ci.yml` (or chosen CI config),
  `scripts/smoke-xvfb.sh` (existing helper to extend), proposed
  interaction harness, `flake.nix` if Nix checks are added, `README.md`
  testing section.
- **Risk / effort:** Medium (M): Xvfb/GL/Servo startup can be flaky; need
  stable timeouts, fixed dark/light state, and image comparison tolerances.
- **Expected impact:** High: prevents regressions and makes the test suite
  a gate for every change.

### P0.7 Performance measurement baseline

- **Status:** Not yet implemented as a repeatable script/baseline; 1.1.1
  added ad-hoc `FENOVIA_STATS` stderr counters, and manual paired A/B
  software-GL measurements are recorded in [CHANGELOG.md](../CHANGELOG.md)
  and [ARCHITECTURE.md](ARCHITECTURE.md). Hardware GPU/battery measurement
  and a committed baseline remain open.
- **Problem:** There is no baseline for startup time, idle CPU/GPU, memory
  per tab, frame timing, or download throughput, so optimization items
  cannot be evaluated. The manual `scripts/smoke-xvfb.sh` helper only
  checks window appearance and screenshot capture; it records no timing or
  resource baseline.
- **Proposed design:** Add a repeatable script that launches Fenovia in a
  controlled Xvfb/display environment with a clean state directory and
  measures: time to first painted frame (add a trace/log event or read
  startup timestamps), process RSS/PSS over scenarios, CPU time while idle
  and during animation, request/repaint counts (add optional counters behind
  a debug env flag), and download throughput to a local HTTP server.
  Scenarios: new tab with `FENOVIA_STILL=1`, new tab animated, one static
  page, one animation-heavy page, 10 background tabs, 100 MiB local
  download. Store results as a table with host/GPU disclaimer; compare
  before/after for P0.1/P0.2. GPU counters can use platform tools when
  available; otherwise report frame count and CPU.
- **Files:** proposed `scripts/bench.sh`, optional instrumentation in
  `shell/src/main.rs`/`liquid.rs`, proposed `docs/PERFORMANCE.md` or a
  section in `README.md`.
- **Risk / effort:** Low-medium (S/M): measurement noise on shared CI/VMs;
  must document environment and treat as trend, not precise benchmark.
- **Expected impact:** Medium: enables data-driven work on P0.1/P0.2 and
  prevents silent performance regressions.

## P1 — Core browser UX, data integrity, downloads

### P1.1 Download cookie/session/referrer integration and Content-Disposition

- **Status:** Not yet implemented.
- **Problem:** Worker threads fetch URLs independently with a generic UA;
  they do not share the browser's cookies, session, authentication,
  referrer, or page headers. Downloads are only triggered by a URL
  extension heuristic or Ctrl+S on the current tab URL, not by web content
  `Content-Disposition` responses. Protected/authenticated downloads fail,
  and Ctrl+S saves raw URL content rather than a rendered page.
- **Proposed design:** Hook Servo's download/content-disposition handling
  if available so page-initiated downloads reach `DownloadManager` with
  target URL, suggested filename, MIME type, referrer, and (where the API
  permits) cookies/session headers. Add an optional header/cookie provider
  abstraction to download requests, prioritizing cookie-jar integration;
  keep Ctrl+S as an explicit fallback (and label it clearly if still raw).
  Add tests with a local HTTP server for headers/filenames and document
  privacy implications.
- **Files:** `shell/src/downloads.rs`, `shell/src/main.rs`
  (`start_download`, delegate/download events, `Command::DownloadCurrent`),
  `shell/Cargo.toml` if APIs/deps change, `url_util.rs` for filename
  handling.
- **Risk / effort:** High (L): depends on Servo 0.9 download/cookie APIs;
  sending cookies to workers needs care to avoid leaking across origins.
- **Expected impact:** High: downloads work for authenticated/protected
  resources and normal web download links; aligns Ctrl+S expectations.

### P1.2 Debounced and segmented persistence

- **Status:** Not yet implemented.
- **Problem:** Saves run synchronously on the event thread and rewrite the
  entire state file (bookmarks, history, provenance, downloads, session)
  on many interactions and delegate events. Large history/download lists or
  frequent title updates can cause UI stalls and disk churn; a crash
  mid-session loses the latest unsaved changes.
- **Proposed design:** Split persistence into segments (for example
  `state.json` for settings, `session.json`, `history.json`,
  `downloads.json`, `provenance.json`) or keep one file with dirty-flag
  sections, and debounce writes (for example 250–500 ms) on a background
  writer thread that reuses atomic temp-file+rename semantics. Flush
  synchronously on close/drop and expose explicit checkpoints. Migrate
  existing single-file state on first load; keep corrupt-backup handling
  and tests per segment. Ensure only one writer serializes snapshots.
- **Files:** `shell/src/storage.rs`, `shell/src/main.rs`
  (`save_session`, `update_history_title`, `sync_downloads`, Drop),
  `shell/Cargo.toml` if a serialization/timer helper is added.
- **Risk / effort:** Medium (M): concurrent writer/testing and migration;
  must guarantee a close does not lose the last debounce window.
- **Expected impact:** Medium-high: smoother UI, less disk wear, safer
  incremental durability, faster startup with large data sets.

### P1.3 Address bar suggestions (history and bookmarks)

- **Status:** Not yet implemented.
- **Problem:** The omni field and new-tab search have no suggestions or
  autocomplete; users must enter exact URLs or rely on search.
- **Proposed design:** Add a dropdown list under the address bar (and
  optionally new-tab search) populated from bookmarks and recent history,
  matching title/URL/host with prefix and substring heuristics, ranked by
  recency/bookmark boost and deduplicated by URL. Support Up/Down
  selection, Enter to open, Escape to close, and mouse click; keep plain
  Enter/typing behavior compatible with `normalize_address`. Bound results
  (for example 8) and optionally include a search row. Add pure ranking
  tests in `url_util.rs` or a new `suggest.rs`.
- **Files:** `shell/src/main.rs` (`Chrome`, `draw`, keyboard handling),
  `shell/src/shortcuts.rs` (if arrow routing changes), `shell/src/url_util.rs`
  or proposed `shell/src/suggest.rs`, `theme.rs` for popup rows.
- **Risk / effort:** Medium (M): keyboard/focus interaction with egui text
  fields and Escape routing; must avoid accidental navigation.
- **Expected impact:** Medium-high: faster navigation and better everyday
  browser feel.

### P1.4 Find-in-page via Servo API with hit count and internal-page highlighting

- **Status:** Not yet implemented.
- **Problem:** Web find evaluates `window.find` without a hit count, match
  index, or reliable highlight semantics. Internal-page find only displays
  a substring count in the find popup and does not scroll to, highlight, or
  select matches. This makes find incomplete and hard to use.
- **Proposed design:** Move web find to Servo's find API if exposed
  (query, next/previous, match count/current); otherwise keep
  `window.find` and add a careful counting/highlighting fallback via
  injected JS where safe. Show `current/total` in the find popup. For
  internal pages, maintain a match list over page rows/data, scroll
  `page_scroll` to the selected match, highlight the matched row/text, and
  make F3/Shift+F3 cycle matches. Handle Escape/focus cleanup consistently.
- **Files:** `shell/src/main.rs` (`find_in_page`, `draw_find_pop`,
  `draw_internal_page`, scroll state), `shell/src/shortcuts.rs`,
  `shell/src/theme.rs` for highlight painting.
- **Risk / effort:** Medium (M): Servo 0.9 API availability; injected
  highlight fallback must avoid breaking pages; internal scroll math.
- **Expected impact:** Medium-high: usable find with visible position and
  counts; accessible internal-page navigation.

### P1.5 Per-tab favicons via `webview.favicon`

- **Status:** Not yet implemented.
- **Problem:** Tabs, dials, history, and download rows use letter avatars
  from the first character of the title, bookmark/history name, or download
  filename (`draw_favicon`), so sites are hard to recognize and branding
  looks placeholder-like.
- **Proposed design:** Subscribe/query `WebView::favicon()` where available
  and on title/load events; decode image data into an egui texture with a
  bounded cache keyed by origin/URL and fallback to the existing letter
  avatar on missing/invalid icons. Paint favicons in tabs, new-tab dials
  (where applicable), history/bookmarks rows, and keep a small persisted or
  in-memory cache. Handle HiDPI sizes and cleanup on tab close.
- **Files:** `shell/src/main.rs` (`Tab`, `Delegate`, `draw`,
  `paint_frame` texture uploads, list rows), `shell/src/icons.rs` /
  `theme.rs` (`draw_favicon` variants), possibly `Cargo.toml` for image
  decoding if not provided by Servo/egui.
- **Risk / effort:** Medium (M): image decoding cost, cache invalidation,
  and Servo favicon API shape; ensure no per-frame texture churn.
- **Expected impact:** Medium: clearer tab identification and visual
  polish.

### P1.6 Tab strip overflow and scrolling

- **Status:** Not yet implemented.
- **Problem:** Tab width is `min(200, available / tab_count)`; beyond a
  dozen tabs each tab becomes tiny and close buttons shrink away. There is
  no overflow menu or horizontal scrolling.
- **Proposed design:** Enforce a minimum tab width, make the strip
  horizontally scrollable (wheel/trackpad, maybe drag), keep the active tab
  visible, and add an overflow/chevron list for hidden tabs on narrow
  windows. Ensure close buttons remain reachable and the blob animation
  tracks scrolled positions. Keep the `<700px` responsive rules intact.
- **Files:** `shell/src/main.rs` (tab layout/input/blob), `theme.rs` if new
  primitives are needed.
- **Risk / effort:** Low-medium (S/M): mostly egui layout/scroll state and
  hit-testing; preserve existing visual design.
- **Expected impact:** Medium: usable many-tab browsing without sacrificing
  the tab design.

### P1.7 Session persistence for per-tab zoom and history

- **Status:** Not yet implemented.
- **Problem:** The session stores only tab URL strings and the active
  index. Per-tab zoom resets to 100% on restart, and back/forward history
  within a tab is lost. Restoration fidelity is low.
- **Proposed design:** Extend the session schema (with backward-compatible
  deserialization of legacy string entries) to store per-tab objects:
  URL, zoom, maybe page/scroll state, and navigation history if Servo
  exposes serializable session history; otherwise restore URL+zoom and note
  the limit. Clamp zoom on load (0.3–3.0), cap session size reasonably, and
  add migration tests in `storage.rs`/`main.rs`.
- **Files:** `shell/src/main.rs` (`Persisted`, `save_session`, `App::resumed`,
  `Tab`), `shell/src/storage.rs` (helpers/tests).
- **Risk / effort:** Medium (M): schema migration, Servo history API
  limits; avoid breaking existing 1.1.0 state files.
- **Expected impact:** Medium: tab restoration feels complete; zoom
  preferences survive restarts.

### P1.8 Single-instance lock and URL handoff

- **Status:** Not yet implemented.
- **Problem:** Each Fenovia process loads and writes the same
  `state.json` with no coordination. Running two instances causes
  last-writer-wins data loss; clicking links in other apps spawns
  competing states.
- **Proposed design:** Take an advisory lock (for example `flock` on a
  lockfile in the config directory) before loading/saving state. A second
  process detects the lock and forwards its URL arguments (`--new-tab`/URLs)
  to the running instance over a local socket or D-Bus/portable IPC, then
  exits cleanly; if handoff is unavailable, show a clear error or refuse to
  start rather than clobber state. Handle stale locks on crash and add
  tests for lock acquisition and argument handoff (non-GUI).
- **Files:** `shell/src/storage.rs` (lock/path helpers), `shell/src/main.rs`
  (`main`, `App::resumed`, IPC listener), `packaging/fenovia.desktop` if
  needed for activation, `Cargo.toml` if an IPC crate is added.
- **Risk / effort:** Medium (M): cross-platform locking/socket details and
  lifecycle cleanup; Linux-first is acceptable for Verdvia.
- **Expected impact:** Medium-high: prevents state corruption and makes
  desktop link launching behave like a normal browser.

### P1.9 Accessibility and keyboard navigation

- **Status:** Not yet implemented.
- **Problem:** Most chrome is custom-painted with manual rects and focus
  handling. Accessibility beyond egui's defaults is minimal; logical focus
  traversal across tabs, toolbar, popups, and internal pages is incomplete,
  and there are no semantic roles/labels for screen readers.
- **Proposed design:** Enable and audit egui's AccessKit integration,
  attach meaningful labels/roles to buttons, tabs, text fields, and list
  rows, and add a deterministic Tab traversal order (tabs → toolbar →
  content) with clear focus rings and Enter/Space activation. Announce page
  load/title/find status through accessible events, respect reduced-motion
  and high-contrast preferences or env settings, and add keyboard-only
  smoke tests (plus manual screen-reader checks on the target OS).
- **Files:** `shell/src/main.rs` (widgets/ids/focus), `shell/src/theme.rs`
  (focus visuals), `shell/src/icons.rs` (decorative icon semantics),
  `flake.nix`/`Cargo.toml` if accesskit features need enabling.
- **Risk / effort:** Medium (M): egui custom painting requires explicit
  accessibility nodes; focus changes can conflict with page keyboard
  routing.
- **Expected impact:** High for accessibility: keyboard/screen-reader users
  can operate the browser; also improves discoverability for all users.

### P1.10 SPA and hash-route history fidelity

- **Status:** Not yet implemented.
- **Problem:** History dedupe compares exact normalized URLs (including
  fragments), only inserts on URL notifications, and titles update only on
  title/load events. SPA navigation (`pushState`/`replaceState`, hash
  routes) can create duplicate entries or miss title updates; replaceState
  cannot replace the current entry.
- **Proposed design:** Inspect Servo's history/URL change notifications to
  distinguish same-document navigation and replaceState. Coalesce
  same-document route updates, optionally update the newest history entry
  in place when only the fragment changes or when replace semantics are
  reported, and keep listening for title changes after `Complete`. Update
  provenance dedupe consistently. Add unit tests for URL equality/replace
  policy and document what Servo exposes.
- **Files:** `shell/src/main.rs` (`notify_url_changed`,
  `notify_page_title_changed`, `notify_load_status_changed`,
  `update_history_title`, `record_provenance`), `shell/src/url_util.rs`
  helpers/tests.
- **Risk / effort:** Medium (M): depends on Servo event fidelity; avoid
  dropping legitimate navigations.
- **Expected impact:** Medium: cleaner history for modern SPAs and hash
  routes; fewer duplicate rows.

## P2 — Desktop completeness and platform privacy

### P2.1 Native context menu, copy/paste menu, and drag-and-drop

- **Status:** Not yet implemented.
- **Problem:** There is no native browser context menu or explicit
  copy/paste menu for chrome or pages, and no drag-and-drop support for
  links/files/tabs. Right-click is forwarded to page JavaScript where
  applicable, which is not a browser menu.
- **Proposed design:** Add a native egui/winit context menu with
  context-appropriate actions: Back/Forward/Reload, Copy/Paste/Cut/Select All
  for editable chrome fields, copy link/page URL, open link in new tab (via
  Servo hit-test/link info if available), save link/image via download
  manager, and tab actions. Support winit `DroppedFile`/dropped URL text to
  open tabs or start downloads, plus optional tab reordering drag with a
  drop indicator. Reuse clipboard abstractions used by egui/Servo.
- **Files:** `shell/src/main.rs` (input handling, popup drawing, commands),
  `shell/src/shortcuts.rs` (if action routing is shared), `theme.rs`.
- **Risk / effort:** Medium (M): platform modifiers, clipboard security,
  and link hit-testing API; keep menu visually consistent with glass UI.
- **Expected impact:** Medium: brings expected desktop browser actions and
  file/link workflows.

### P2.2 Reader mode

- **Status:** Not yet implemented.
- **Problem:** There is no distraction-free reader view; users cannot
  isolate article text from page chrome/ads.
- **Proposed design:** Provide a reader toggle (for example menu action and
  shortcut) that extracts main article content, ideally through a Servo
  reader/readability facility if available, otherwise a conservative
  script-based extraction checked against common pages. Render extracted
  title/body in a native egui reader view with typography and theme
  controls, preserving links and navigation back to the page. Never claim
  perfect extraction; show failure state cleanly.
- **Files:** `shell/src/main.rs` (`Page` variant or overlay, extraction
  action, reader drawing), `theme.rs` typography/rendering helpers,
  `url_util.rs` if extraction helpers are shared.
- **Risk / effort:** Medium-high (M/L): extraction quality/security
  (sanitize HTML/links), page integration.
- **Expected impact:** Medium: better long-form reading and accessibility.

### P2.3 Per-site permission prompts and OS sandbox evaluation

- **Status:** Not yet implemented.
- **Problem:** Sites have no per-origin permission prompt/policy for
  sensitive capabilities, and the whole shell plus Servo runs without an
  OS sandbox. Sensitive web features either fail or rely on engine defaults
  without user control.
- **Proposed design:** Add a per-origin permission store (allow/deny/ask,
  persisted in state) and a delegate/permission hook for capabilities
  Servo exposes (for example geolocation, notifications, camera/mic,
  clipboard, pointer lock), with a native permission prompt tied to the
  origin and a shield/settings management view; default deny. Separately
  evaluate Linux sandboxing (seccomp, namespaces/bubblewrap, or splitting
  the engine process) as a design spike, documenting tradeoffs with file
  downloads and GPU access.
- **Files:** proposed `shell/src/permissions.rs`, `shell/src/main.rs`
  (delegate hooks, prompt UI), `shell/src/storage.rs` (persisted decisions),
  `theme.rs`, `docs/ARCHITECTURE.md`.
- **Risk / effort:** High (L): API availability and sandbox complexity;
  security-sensitive implementation needs careful review.
- **Expected impact:** High: user trust and defense-in-depth for untrusted
  web content.

### P2.4 Private mode / ephemeral sessions

- **Status:** Not yet implemented.
- **Problem:** There is no private browsing mode; all page visits,
  cookies, and provenance are persisted to the user's state and profile.
- **Proposed design:** Add a private tab/window mode with an in-memory
  `Persisted`/session override, isolated cookie/cache storage if Servo
  exposes separate storage contexts, excluded history/provenance/session
  persistence, and clear visual marking. Downloads may still create files
  with explicit confirmation. Clear ephemeral state on close/crash recovery
  policy, and test that no state file changes occur in private mode.
- **Files:** `shell/src/main.rs` (session mode, persistence gating, UI
  indicator), `shell/src/storage.rs`, `theme.rs`, `shell/src/shortcuts.rs`
  if a shortcut is added.
- **Risk / effort:** Medium-high (M/L): depends on Servo storage isolation
  APIs; must carefully gate every persistence path.
- **Expected impact:** Medium-high: privacy for sensitive browsing and
  parity with mainstream browsers.

### P2.5 Extension support

- **Status:** Not yet implemented.
- **Problem:** Fenovia has no extension system and cannot run WebExtensions,
  so users cannot add content blockers, password managers, or other
  browser extensions.
- **Proposed design:** Evaluate Servo's future/current extension embedding
  support and define a minimal extension API/permissions model when
  available. If full WebExtensions are unavailable, offer a bounded
  user-script/user-style manager on top of `UserContentManager` with
  explicit per-origin permissions and safe storage; do not claim
  compatibility with Chrome/Firefox extensions. Include enable/disable,
  update/remove, and security documentation.
- **Files:** proposed `shell/src/extensions.rs`, `shell/src/main.rs`
  (UserContentManager wiring, UI), `shell/src/storage.rs` (metadata),
  `shell/Cargo.toml` if dependencies are needed.
- **Risk / effort:** High (XL): large scope, security model, engine
  dependencies.
- **Expected impact:** Long-term ecosystem value; large effort.

### P2.6 IME composition improvements

- **Status:** Not yet implemented.
- **Problem:** IME handling is minimal (`Preedit` → Servo Composition
  Start/Update/End, `Commit`, `Disabled` → Dismissed, `Enabled` ignored).
  Candidate window positioning, dead keys, and some platform IME sequences
  are not handled richly.
- **Proposed design:** Track the focused editable's caret/surrounding rect
  if Servo/winit exposes it and set candidate window position where the
  platform supports it; refine composition state transitions for dead keys
  and `Unidentified` events; ensure IME is only routed to the active page
  when chrome is not editing; add manual test matrix for CJK and dead-key
  layouts on X11/Wayland.
- **Files:** `shell/src/keyutils.rs`, `shell/src/main.rs` (IME routing in
  `window_event`), `docs/ARCHITECTURE.md`.
- **Risk / effort:** Medium (M): platform/IME variability hard to automate.
- **Expected impact:** Medium for international users; fewer broken text
  inputs.

### P2.7 Touchpad/wheel gestures and pinch zoom

- **Status:** Not yet implemented.
- **Problem:** Wheel handling scales line deltas by a fixed 76 px and
  forwards to Servo; there is no pinch-to-zoom, touch scrolling, or
  dedicated horizontal gesture handling. Laptops/tablets have limited
  navigation ergonomics.
- **Proposed design:** Handle winit touch/pinch gesture events if available
  (resize/zoom active page using the same 0.3–3.0 zoom clamp), support
  smooth pixel deltas and horizontal wheel/trackpad panning, and optionally
  add trackpad back/forward gestures. Guard against Ctrl+wheel page zoom
  conflicts; add manual test notes.
- **Files:** `shell/src/main.rs` (window event wheel/touch handling),
  `shell/src/shortcuts.rs` if zoom action is reused.
- **Risk / effort:** Medium (M): winit/platform gesture differences;
  coordinate conversion with toolbar offset.
- **Expected impact:** Medium: better laptop/tablet experience.

### P2.8 Printing (print/PDF)

- **Status:** Not yet implemented.
- **Problem:** There is no print or print-to-PDF support.
- **Proposed design:** Once a Servo print/page-render API is available,
  add a Print action that renders the current page to a paginated output
  and invokes the platform print dialog or exports PDF to a chosen path
  (reusing `DownloadManager`/file picker patterns). Until then, document
  the gap and avoid promising a fake screenshot print. Add preview if
  feasible.
- **Files:** `shell/src/main.rs` (menu/action/shortcut), `shell/src/downloads.rs`
  or new print module, `shell/Cargo.toml`/`flake.nix` for PDF/print
  dependencies.
- **Risk / effort:** High (L): Servo print API dependency and native print
  dialogs.
- **Expected impact:** Medium: required for document workflows; can wait
  for engine support.

## P3 — Longer-term Verdvia and platform work

### P3.1 Verdvia Resident/judge integration for provenance

- **Status:** Not yet implemented.
- **Problem:** Provenance records are collected (host, URL, title,
  verdict `UNJUDGED`, empty `branch_of`, timestamp) but no Resident UI or
  judge consumes them; the 1.0.0 Resident panel/dial/branching UI was
  removed in 1.0.1. The persisted legacy `dial` field has no UI. Verdvia's
  vision of typed shared state and compounding verdicts is not wired.
- **Proposed design:** Define a typed provenance/judgment interface
  (outside the browser repo or via a clear local service contract) that
  can read/update records without scraping the UI; add per-source trust
  history, branch provenance (if branching returns), and a native panel
  consistent with Phantom's design only when approved. Keep user control
  over what is shared and never silently execute actions. Add schema/version
  migration and tests.
- **Files:** `shell/src/main.rs` (provenance model/interface), proposed
  `shell/src/provenance.rs`, `shell/src/storage.rs`, plus cross-repo
  Verdvia integration.
- **Risk / effort:** High (XL): cross-project design, privacy/trust
  semantics, UI scope.
- **Expected impact:** High for Verdvia's product vision; not required for
  baseline browser correctness.

### P3.2 Stronger isolation architecture (multi-process / site isolation)

- **Status:** Not yet implemented.
- **Problem:** Servo runs in the same process as the browser chrome and
  local state. A memory-safety bug in the engine or a compromised renderer
  could access the user's session/state; there is no site isolation across
  tabs.
- **Proposed design:** Evaluate Servo's out-of-process/multi-process
  embedding support or a future split renderer; define IPC for navigation,
  input, rendering surfaces, downloads, and permission calls; combine with
  the P2.3 OS sandbox. Keep the single-process mode as a fallback for
  constrained environments and document the threat model.
- **Files:** architectural work across `shell/src/main.rs`,
  `shell/Cargo.toml`, `flake.nix`, packaging, plus new IPC modules.
- **Risk / effort:** Very high (XL): major architectural change dependent
  on Servo capabilities.
- **Expected impact:** High long-term security/robustness; not a near-term
  task.

### P3.3 Multi-window browsing and tab drag-out

- **Status:** Not yet implemented.
- **Problem:** Fenovia has one window and no way to move a tab to another
  window or open multiple windows; power users lose workspace flexibility.
- **Proposed design:** Refactor `AppState`/tab ownership to support shared
  session and per-window tab sets once single-instance IPC exists; share one
  Servo/UserContentManager context where safe, add New Window action and
  drag-tab-to-new-window, and track window geometry. Coordinate with P1.8
  and P1.6.
- **Files:** `shell/src/main.rs` (window/state ownership refactor),
  `shell/src/storage.rs` (per-window session schema), `theme.rs`.
- **Risk / effort:** High (L): large refactor of state and event handling.
- **Expected impact:** Medium: desktop parity for multi-window workflows.
