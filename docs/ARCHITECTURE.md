# Fenovia architecture

This document describes release **1.3.0** (2026-12-24). Fenovia is Verdvia's
browser: a single native Rust process embedding Servo for web rendering and
drawing Phantom's liquid-glass chrome in egui over it. The old 0.2-era
`fenovia.py` / `servoshell --headless` process boundary is gone. For the
prioritized list of what is still missing, see
[UPGRADES.md](UPGRADES.md).

## Single-process shape

```
┌───────────────────────────── fenovia (one process) ─────────────────────────────┐
│ main.rs                                                                         │
│   winit 0.30 EventLoop ── ApplicationHandler ── App/AppState                    │
│        │                                                                        │
│        ├── egui 0.34 / egui_glow ── native chrome + internal pages              │
│        │        ├── liquid.rs PaintCallback (GLSL liquid field)                 │
│        │        └── WebView render_to_parent_callback (blit offscreen)          │
│        │                                                                        │
│        ├── Servo 0.9 (servo crate, webgl feature)                               │
│        │        ├── WebView per tab, WebViewDelegate + GlobalDelegate          │
│        │        ├── filters::FilterList (bundled + user filters.txt)            │
│        │        ├── UserContentManager (document.cookie shield script)          │
│        │        └── offscreen GL render → window GL context                     │
│        │                                                                        │
│        ├── downloads.rs  DownloadManager (worker threads, ureq+rustls)          │
│        ├── storage.rs    atomic JSON state (state.json)                         │
│        └── page_error.rs PageError/ErrorKind model (error + crash state)         │
└─────────────────────────────────────────────────────────────────────────────────┘
```

Modules:

- `main.rs` — window/event loop, `AppState`, `Tab`, `Chrome`, `Persisted`,
  commands, Servo delegates, shared HTTPS-first policy application and
  one-shot fallback, native error page/retry/back/crash recovery, chrome/
  internal-page/error-page drawing, input/focus/IME routing, CLI handling.
- `page_error.rs` — pure `ErrorKind { Load, Certificate,
  HttpsFallbackFailed, Crash }` and `PageError { url, retry_url, kind,
  detail }` model: constructors, exact Servo error-title mapping, headings/
  messages/action labels, and crash-detail sanitization (control chars/
  newlines collapsed, 160-char cap with `…`). Unit-tested without window or
  engine state.
- `liquid.rs` — the design's WebGL liquid shader ported to a glow
  `PaintCallback` using GLSL `#version 150 core`.
- `theme.rs` — dark/light `Palette`, Outfit font definitions from embedded
  TTF assets, painting helpers (glass surfaces, focus glow, blob tabs,
  logo, letter favicons, checkboxes/selects).
- `icons.rs` — stroke icons traced from `ui/index.html` SVG paths.
- `keyutils.rs` — winit `KeyEvent` → `keyboard-types`/Servo `KeyboardEvent`
  conversion, adapted from Servoshell (MPL-2.0; attribution in
  `NOTICE.md`).
- `storage.rs` — paths, crash-safe JSON writes, corrupt-state backup.
- `url_util.rs` — address normalization, search engines, download-URL
  detection, percent-decoding, filename sanitization and unique paths,
  local-host detection (`is_local_host`), and the shared HTTPS-first policy
  (`SecureTarget`, `navigation_host_key`, `secure_navigation_target`).
  Tracker-host matching moved to `filters.rs` in 1.2.0.
- `filters.rs` — request filter engine: bundled curated domain list, ABP/uBO
  subset parser, dynamic-programming URL matcher, options, exceptions, user
  `filters.txt` loader, rule statistics. Also uses the direct
  `content-security-policy = "0.9"` dependency (already locked at 0.9.0)
  for Servo `Destination` type mapping in `main.rs`.
- `downloads.rs` — threaded `DownloadManager`, records, cancellation,
  progress updates, `.part` handling.
- `shortcuts.rs` — pure key/modifier mapping and repeatability, unit-tested
  without window events.

## Event loop and lifecycle

`main()` parses arguments (`-h/--help`, `-V/--version`, `--new-tab`,
URLs; unknown options starting with `-` are ignored), installs the rustls
aws-lc-rs crypto provider, and creates a winit `EventLoop` with a
`WakerEvent` user event. `App::resumed` creates the winit window, a
`WindowRenderingContext`, and an `OffscreenRenderingContext` from it.
`EguiGlow` is created against the offscreen GL API.

Startup:

1. A named `fenovia-repaint` thread is spawned with a condition variable and
   the earliest due `Instant`; egui's repaint callback updates that due
   time, and the thread wakes the winit loop via an `EventLoopProxy` when
   the deadline passes. The same proxy is wrapped as `Waker`
   (`EventLoopWaker`) for Servo and the download manager.
2. `ServoBuilder::default().event_loop_waker(...).build()` creates Servo;
   logging is initialized.
3. `Persisted` state is loaded from `storage::state_path()`;
   `DownloadManager::new` recovers active records as `interrupted`; changes
   are written back if recovery altered them.
4. `UserContentManager` is created, `FilterList::load_user_file` loads the
   bundled rules plus `$XDG_CONFIG_HOME/fenovia/filters.txt` (fallback
   `$HOME/.config/fenovia/filters.txt`, same directory as `state.json`),
   `GlobalDelegate` is installed with `servo.set_delegate(...)`, and
   `apply_shield()` adds the cookie script (and clears the cookie jar) if
   the cookie shield is enabled.
5. With no CLI URLs: if `restore_tabs` is false or the saved session is
   empty, one New tab is opened; otherwise each saved entry is reopened as
   a native page or web tab, and `session_active` is restored. Web entries
   opened through `new_tab` go through the shared HTTPS-first policy (per-
   session downgraded hosts are honored). With CLI URLs: each argument is
   normalized; download-extension URLs open a Downloads tab and start a
   download; `fenovia://...` internal addresses open that native page;
   everything else opens a web tab through `new_tab`, which applies the
   same shared HTTPS-first policy. Reopened closed web tabs also use
   `new_tab` and the shared policy.
6. Focus is synchronized, the window title is updated, the session is saved,
   and `App::Initial` becomes `App::Running`.

`window_event` calls `servo.spin_event_loop()` at entry, then handles the
event. `user_event` (woken by Servo, downloads, or the repaint thread) also
calls `servo.spin_event_loop()`, `sync_downloads()`, and requests a redraw.
`CloseRequested` and `closed` save the session and exit. `Drop for
AppState` also calls `save_session()` and drops tab WebViews before the
shared state.

Resize updates the parent and offscreen GL contexts and marks every tab
`needs_paint`. Scale-factor changes push the new HiDPI scale to every
WebView and mark tabs dirty.

## Rendering path

`paint_frame()`:

1. Makes the offscreen context current and runs `egui.run(&window, ...)`,
   whose closure calls `draw()`.
2. `draw()` paints the native UI and returns `Vec<Command>`; after the
   egui closure returns, `paint_frame` applies those commands
   (`apply`). Keeping commands out of the draw closure avoids mutable
   borrow conflicts while `Chrome` is snapshotted.
3. Makes the offscreen context current again, calls
   `parent_context.prepare_for_rendering()`, `egui.paint(&window)`, and
   `parent_context.present()`.

Inside `draw()`:

- The background layer gets `liquid::paint` with the full window rect,
  a visible rect, palette ink, light flag, shader time (`t + 8`, or frozen
  at `8` in still mode), and normalized pointer position. The visible rect
  narrows to the top chrome band (`full.min.y .. full.min.y + top_h`, where
  `top_h` is the 52 px strip + 56 px toolbar + optional 33 px marks) on an
  active `Page::Web` tab **with no active error** because the opaque WebView
  blit covers `content_rect` below; otherwise (internal pages and the native
  error page) it is the full rect. `liquid.rs`
  compiles/links a GLSL `#version 150 core` program once per thread-local
  GL context (a simple full-screen triangle; vertex `in vec2 a`, explicit
  `out vec4 frag_color` instead of WebGL-style `attribute`/`precision
  mediump`/`gl_FragColor`) because surfman/servo-paint-api creates an
  OpenGL 3.2 core profile, and draws with uniforms `r`, `m`, `t`, `l`;
  uniform locations are cached when the program is built and failed builds
  are memoized per thread after deleting shaders/program/VAO/buffer. The
  callback keeps the full window rect, full viewport, and uniforms
  unchanged; fragment work is scissor-clipped to
  `visible ∩ info.clip_rect` via `gl.scissor` (skipping when the
  intersection is empty), then `info.clip_rect_in_pixels()` is restored
  after the draw. If the callback viewport is not the full screen it falls
  back to the full viewport. Light mode mixes the shader's
  invert/hue-rotate result at 0.45. If shader setup fails it logs and skips
  drawing.
- Chrome is drawn in egui: tab strip (52 px), toolbar (56 px), optional
  bookmarks bar (33 px), floating menu and shield popups (270 px), a
  dynamic-width find popup (~218 px + hit text), and internal pages. Layout
  is manual with absolute rects and `<700px` rules.
- If the active tab is `Page::Web` **and `tab.error` is `None`**,
  `paint_webview` computes the content rect in physical pixels from the egui
  `pixels_per_point`, resizes the WebView when the size changed, applies the
  tab's zoom if it differs from `webview.page_zoom()`, and calls
  `webview.paint()` into the offscreen context only when `tab.needs_paint`
  (or a size change) is set, presenting that offscreen context and
  incrementing `frames_painted`. It then adds a background-layer
  `PaintCallback` that calls `render_to_parent_callback()` to blit the
  offscreen image into the parent window under the egui chrome. If
  `tab.error` is `Some(PageError)`, the draw branch does **not** call
  `paint_webview`; the WebView is hidden/unfocused by `sync_webview_focus`
  and the content rect draws the native error page instead (see "Error
  pages and crash recovery"). `paint_frame` increments `frames_drawn` each
  frame.
- Native internal pages (`NewTab`, `Settings`, `History`, `Bookmarks`,
  `Downloads`, `About`) are pure egui; they are not Servo documents and do
  not require a WebView. The native error page is likewise pure egui drawn
  in the content rect of a `Page::Web` tab. `Page::from_address` maps
  `fenovia://...` strings to the internal variants. Each tab still owns an
  initialized WebView used when the tab switches to a web URL.

Only the active tab is painted into the visible content rect. Other tabs'
WebViews remain alive but hidden (see "Background WebView throttling and
occlusion" below); hidden/internal WebView frame-ready callbacks are
counted and ignored rather than setting paint state or requesting redraws.
A tab with an active `PageError` is also hidden/unfocused and its frame-
ready callbacks are ignored; its native error page is drawn by egui. There
is no full engine suspension in Servo 0.9: hidden WebViews still run
network requests and timers at a ~1 Hz minimum, and their content is not
painted until activated; activating a tab marks it dirty and redraws it.

## State model

`Persisted` (JSON, serde):

- `bookmarks: Vec<(String, String)>` — title and URL; defaults to Servo,
  GitHub, MDN, Rust, Wikipedia; no cap.
- `history: Vec<(String, String, String)>` — title, URL, `HH:MM` clock;
  capped at 200; inserted newest-first only for `http`/`https` URLs and
  only when the newest entry is not the same URL.
- `provenance: Vec<ProvRecord>` — host, URL, title, verdict, `branch_of`,
  `when`; capped at 300; `http`/`https` only; verdict starts `UNJUDGED`;
  current UI passes an empty `branch_of`; first entry is skipped if the same
  URL ignoring fragment would be re-added.
- `downloads: Vec<DownloadRecord>` — persisted snapshots of the download
  manager.
- `session: Vec<String>`, `session_active: usize` — tab URLs (web URL or
  `fenovia://...` address) and active index.
- `closed_tabs: Vec<String>` — LIFO-ish stack capped at 20; stored on tab
  close and popped by Reopen closed tab.
- `light_theme`, `show_bookmarks_bar`, `restore_tabs`,
  `search_engine` (default `DuckDuckGo`).
- `shield_trackers`, `shield_cookies`, `shield_https` (all default true).
- `dial` — legacy string defaulting to `shadow`; no current UI uses it.

Newer fields use `#[serde(default)]` so older state files load with
defaults. There is no schema version field. Authentication-free persistence:
state is plain JSON (0600 on Unix by temp-file mode and rename; parent
directory permissions are whatever the OS creates).

Runtime-only state:

- `Tab`: `webview`, `id`, `page`, `title: Arc<str>`, `url`, `zoom` (default
  1.0, clamped 0.3–3.0 by zoom commands; not persisted), `needs_paint`,
  `focused`, `shown` (both initialized to Servo's `true, true` defaults),
  pixel `size`, `https_fallback: Option<HttpsFallback>` and
  `fallback_in_progress: bool` (one-shot HTTPS→HTTP fallback tracking), and
  `error: Option<PageError>` (active native error state). `HttpsFallback`
  stores the original HTTP `Url`, the upgraded `Url`, and the normalized
  `host_key`; all of these are runtime-only and not persisted.
- `Chrome`: location text plus `location_dirty`, focus request flags for
  location/new-tab search/find, `search_text`, `find_text`, popup open
  booleans and rects, `toolbar_height`, blob animation state, loading sweep
  start, internal-page scroll and content height.
- `AppState`: window, Servo, offscreen context, `DownloadManager`, egui,
  `RefCell<Vec<Tab>>`, active index, chrome, persisted state, current
  modifiers and cursor, `UserContentManager`, cookie script handle,
  `filters: FilterList`, session-only `blocked: Cell<u64>` (incremented
  once per matching filter interception callback — see "Request filters"),
  session-only `https_downgraded: RefCell<HashSet<String>>` (normalized
  host keys downgraded for this process only), `test_error_injected:
  Cell<bool>` (one-shot synthetic error injection), closed flag, window
  focus flag, `occluded: Cell<bool>` (fed by `WindowEvent::Occluded`),
  `pressed_web: Option<(WebViewId, ServoMouseButton)>`,
  `pointer_in_page`, `ime_composing`, and session frame counters
  `frames_drawn`, `frames_painted`, `frames_ready_active`,
  `frames_ready_ignored`, plus `stats_next` for 5-second diagnostics.

`sync_chrome_location` only updates the address bar when `location_dirty` is
false. Blurring the location field clears dirty and restores the current
tab's URL/address. `sync_webview_focus` computes
`suspended = occluded || window.is_minimized() == Some(true)` and gives
visibility and focus only to the active `Page::Web` tab with no active
error (`tab.error.is_none()`) when not suspended: it calls
`WebView::show()`/`hide()` and `set_focused()` only when a tab's
`shown`/`focused` state changed. Showing a tab marks `needs_paint` and
requests a redraw. It runs after new tab, navigation, activation, close,
load-status, crash/error, focus, occlusion, and resize events, and at
startup. Window title is `"<active tab title> — Fenovia"` when a title
exists, otherwise `Fenovia`.

## Commands and navigation

UI interactions push `Command` values, applied after the draw pass:

- `Navigate(address)` → `navigate_active`; `NewTab`; `CloseTab(index)`;
  `ReopenClosedTab`; `CycleTab(delta)`; `ActivateTab(index)`;
  `Back`/`Forward`/`Reload`/`HardReload` (reload is the same call for both,
  and Back/Reload/HardReload route to the active error actions when a
  native error is shown); `ErrorRetry`/`ErrorBack`; `Home`;
  `ToggleBookmark`; `OpenPage(Page)`; window minimize/maximize/
  close/fullscreen; `ToggleTheme`; `ToggleBookmarksBar`;
  `ToggleRestoreTabs`; `CycleSearchEngine`; `Find(text)`;
  `DownloadCurrent`; `CancelDownload(path)`; `RemoveDownload(path)`;
  `ClearHistory`; `Zoom(factor)`; `ZoomReset`; `ShieldChanged`.

`apply` excludes a small set of transient commands from `save_session`
(find, zoom/reset, back/forward/reload, error retry/back, download
cancel/remove, minimize/maximize/fullscreen); everything else, including
`WindowClose`, triggers `save_session`.

`navigate_active` is the central in-window navigation path:

1. `url_util::normalize_address(address, search_engine)`.
2. Apply the shared HTTPS-first policy through `secure_target` /
   `url_util::secure_navigation_target(url, shield_https,
   &https_downgraded)`: non-local `http` URLs upgrade to `https` and drop
   an explicit `:80` port unless the host is in the session downgrade set
   or the HTTPS shield is off (see "HTTPS-first navigation policy").
3. If `is_download_url` matches the upgraded target's last path segment
   against the known extension list, start a download for the upgraded URL
   (preliminary upgrade parity) and navigate to `fenovia://downloads`.
4. If the address is a `fenovia://` internal page, switch the active tab's
   `page`/`title` without loading a WebView URL (clearing any error/fallback
   state).
5. Otherwise parse the target URL, switch the tab to `Page::Web`, set URL
   and a host-derived title, clear error state, store the one-shot
   `HttpsFallback` metadata, call `webview.load(url)`, reapply non-default
   zoom, and record provenance.
6. Clear dirty/overlay/scroll state, kick the loading sweep, sync focus and
   title, request a redraw.

`Back` calls `back_from_error()` when an error is active; `Reload` and
`HardReload` call `retry_active_error()` when an error is active;
`Forward` is ignored in error state. `ErrorRetry` clears the error/fallback
state, applies the shared policy to the error's `retry_url`, loads it, and
records provenance; `ErrorBack` clears the error and calls `go_back(1)`
only when the WebView `can_go_back()` (the Back pill is disabled and a
no-op otherwise).

`normalize_address` rules live in `url_util.rs`: empty → `fenovia://newtab`;
accepted schemes (`http`, `https`, `fenovia`, `file`, `about`) are
lowercased and preserved, and `://` URLs pass through even if they contain
spaces (there is no host validation, so `http://` passes through);
`http`/`https` without `//` search; dangerous schemes
(`javascript`, `data`, `vbscript`, `blob`, `mailto`, `tel`, `sms`, `ftp`,
`ws`, `wss`, `chrome`, `chrome-extension`, `moz-extension`, `edge`,
`view-source`, `jar`, `magnet`) search; other input with whitespace
searches; host:port parsing validates ports and IPv6 brackets; local hosts
get `http://`; non-local host:port gets `https://`; hostname-like input gets
`https://`; everything else searches. `SEARCH_ENGINES` is
`["DuckDuckGo", "Google", "Bing", "Brave", "Startpage"]`, each with its
URL template, and unknown values fall back to DuckDuckGo.

## HTTPS-first navigation policy (P0.4, `url_util.rs`)

`secure_navigation_target(url, shield_https, downgraded_hosts) ->
SecureTarget { url, upgraded }` is the single shared policy:

- It acts only on `http` URLs when `shield_https` is true; with the shield
  off or for non-`http`/`https` schemes it returns the URL unchanged with
  `upgraded = false`.
- `is_local_host` excludes `localhost`, loopback and private IPv4
  addresses, IPv6 loopback (`::1`, including bracketed input), and names
  ending in `.local`/`.localhost` (trailing-dot and case normalized).
- Hosts whose normalized key (`navigation_host_key`: trim dots/whitespace,
  lowercase) is in the session-only `https_downgraded` set are left HTTP.
- An upgrade changes the scheme to `https` and drops an explicit `:80`
  port while preserving non-80 ports, path, query, and fragment.

The policy is applied in both Fenovia-controlled entry paths:

- `new_tab` for `Page::Web` URLs: CLI startup URLs, restored-session web
  tabs, and reopened closed-tab web entries. The tab stores the one-shot
  `HttpsFallback { original, upgraded, host_key }` when an upgrade occurs.
- `navigate_active`: address bar, new-tab dials, bookmarks, history,
  Home/OpenPage, and the download-URL extension check/start (which receives
  the upgraded target for preliminary upgrade parity). `retry_active_error`
  also applies the policy to the error's `retry_url`.

Fallback and downgrade flow:

1. The tab's `https_fallback` holds the original HTTP URL, upgraded HTTPS
   URL, and normalized host key while the upgraded URL is loading.
2. Error titles are detected at `LoadStatus::Complete` (Servo failures emit
   Started/URL/title/HeadParsed/Complete; `Stopped` is not relied on).
   `notify_page_title_changed` skips recording exact error titles, and
   `notify_load_status_changed` calls `handle_servo_load_error` when
   `webview.page_title()` matches `page_error::from_servo_error_title`
   (`Error loading page` / `Certificate error`).
3. If the failed URL matches the upgraded URL and the host is not already
   downgraded: insert the host key into the session `https_downgraded` set,
   rewrite the newest history entry if it points at the failed HTTPS URL to
   the original HTTP URL with a host-placeholder title, clear the fallback
   and error, set `fallback_in_progress = true`, set the tab URL/title to
   the original HTTP URL, save session, and `webview.load(original_http)`.
   Later navigations to that host go HTTP directly for the rest of the
   session.
4. If the fallback load also fails, `fallback_in_progress` produces
   `PageError::https_fallback_failed(failed_url, failed_url)` and the native
   error card; it does not retry again (bounded, no loop).
5. Direct un-upgraded HTTPS (or non-upgrade) failures produce
   `Load`/`Certificate` native errors without fallback.
6. `notify_url_changed` ignores a stale initial `about:blank` callback when
   a tab already has an HTTP(S) URL (racing address-bar navigation), so the
   pending navigation is not overwritten and fallback metadata is not
   cleared; it also clears fallback metadata when a committed URL is not the
   upgraded URL.

Downgrade is surfaced only through the existing address bar showing
`http://...`; no new chrome, badge, or popup was added. The downgrade set
is session-only and is not persisted in `state.json`.

Engine-limited coverage matrix:

| Navigation/resource | Upgraded? | Notes |
|---|---|---|
| Fenovia-controlled entry (CLI, restored/reopened tab, address bar, dials, bookmarks, history, Home/OpenPage) | Yes (non-local HTTP, shield on) | Shared policy; session downgrade respected |
| Direct `https://` loads and local/private hosts | No | HTTPS left as-is; local hosts excluded |
| One-shot HTTPS failure | Falls back once to HTTP | Exact Servo error title at `Complete`; host marked downgraded for session |
| In-page JS navigation (`location`, links) | No | No safe Servo 0.9 delegate/policy hook; cancel+load risks navigation wedge, `request_navigation` lacks frame/method info, global `network_enforce_tls_enabled` breaks local exclusions and lacks fallback |
| Iframe child HTTP navigation | No | After HTTPS top document, Servo does not request the HTTP child and reports mixed content |
| POST/non-GET forms | No | Form bodies/API limits; measured HTTP POST remains HTTP |
| Redirect hops and subresources | No | Servo reports the original URL on redirects and exposes no mutation/redirect hook |

## Error pages and crash recovery (P0.5, `page_error.rs`)

`PageError` is the shared model (`ErrorKind { Load, Certificate,
HttpsFallbackFailed, Crash }`, `url`, `retry_url`, `detail`) with
`load`, `certificate`, `https_fallback_failed`, and `crash` constructors.
`from_servo_error_title` matches Servo's built-in error titles exactly
(`Error loading page` → Load, `Certificate error` → Certificate). Load,
Certificate, and HttpsFallbackFailed share heading `This page couldn't be
loaded` and action `Retry`; Crash uses heading `Page crashed` and action
`Reload`. Crash detail collapses ASCII control characters/newlines to
spaces, trims, returns `None` if empty, and caps at 160 chars with `…`.

State and rendering:

- `Tab.error: Option<PageError>` is runtime-only. When set,
  `sync_webview_focus` treats the tab as not active-web, hiding and
  unfocusing its WebView; `notify_new_frame_ready` ignores its frames, and
  `active_web_content()` returns false (mouse/keyboard/IME/wheel routing
  falls to egui) while `active_error()` exposes the error to the draw pass.
- The native error page is drawn in `content_rect` with the existing glass
  design language: a centered `glass_surface` card with heading, fitted URL,
  wrapped message, a violet Retry/Reload pill, and a Back pill. Back is
  visually dimmed and disabled when `webview.can_go_back()` is false (click
  is a no-op). No toolbar/chrome changes.
- While an error is active, the draw branch skips `paint_webview` and the
  liquid shader uses the full window rect instead of the top chrome band
  (scissor only applies to actual WebView content). Find (`window.find`) and
  page zoom commands are gated off the hidden WebView.
- `Command::ErrorRetry` clears the error and fallback state, applies the
  shared HTTPS-first policy to `retry_url`, loads the target (reapplying
  zoom), records provenance, and saves the session. `Command::ErrorBack`
  clears the error/fallback state and calls `go_back(1)` only when the
  WebView can go back. Chrome Back/Reload/HardReload route to error
  actions when an error is active; Forward is ignored in error state.

Crash recovery:

- `notify_crashed(webview, reason, ...)` logs the reason and sets
  `PageError::crash(tab.url, tab.url, &reason)` on the tab, sets the title
  to the error heading, clears fallback state, hides the WebView, saves the
  session, updates the window title, and redraws. The WebView handle remains
  valid and Reload/Retry clears the error and calls `webview.load` on the
  tab URL; Servo replaces the pipeline and loads its `crash.html`, which the
  native error page overrides.
- Error/fallback handling skips recording error titles and ignores URL
  updates while an error is active, avoiding history/title pollution.

Synthetic error hook:

- `FENOVIA_TEST_ERROR` is read once through `OnceLock` with the same
  truthy parsing as the other env flags: unset, empty, `0`, `false`, `no`,
  and `off` mean disabled; case-insensitive `crash` yields `Crash`, any
  other truthy value yields `Load`. On the first Web `LoadStatus::Complete`,
  if not already injected (`test_error_injected`), the tab gets the selected
  `PageError` (load URL or crash with detail `simulated renderer crash`),
  using the same `draw_error_page` UI path; the hook is consumed once so
  Retry/Reload loads the real page. The synthetic crash sets the error UI
  directly and does **not** invoke `notify_crashed` (no real pipeline panic
  is forced); the real callback is integrated against the same model.

## Servo delegate

`Delegate(*const AppState)` implements `servo::WebViewDelegate`; the raw
pointer is safe only because `AppState` lives for the whole event loop and
callbacks run while it is alive. `GlobalDelegate(*const AppState)`
implements `servo::ServoDelegate` with the same pointer lifetime and is
installed once with `servo.set_delegate(Rc::new(GlobalDelegate(...)))`.
Callbacks on the WebView delegate:

- `notify_new_frame_ready(webview)` — acceptance is filtered and coalesced:
  a frame is accepted only when the WebView belongs to the active tab,
  `tab.page == Page::Web`, `tab.error.is_none()`, `tab.shown` is true, and
  the window is not occluded or minimized (`suspended` false). Accepted
  frames set that tab's `needs_paint = true` (coalescing multiple callbacks
  into one paint), increment `frames_ready_active`, and request a redraw.
  All other frame-ready callbacks increment `frames_ready_ignored` and do
  not set paint state or request a redraw.
- `notify_page_title_changed(webview, title)` — for non-empty titles on a
  `Page::Web` tab with no active error, stores the title, updates the
  matching history entry's title, updates the window title, and redraws.
  Exact Servo error titles (`from_servo_error_title`) are skipped so they
  do not pollute tab/history titles.
- `load_web_resource(webview, load)` — when tracker blocking is on,
  evaluates the request against `AppState.filters` with source `"webview"`
  (document host taken from `request.referrer_url`); on a match increments
  the session blocked counter and cancels the load (`intercept` a
  `WebResourceResponse` then `.cancel()`, a network error / `Load
  cancelled`, not an empty 200). Otherwise the load continues normally.
  Embedder `WebView::load` main-frame loads also arrive here (and are
  cancelled on a match, with the tab title falling back to the host).
  `load_web_resource` covers main documents, iframes, scripts/workers,
  styles, images, fonts, media, XHR/fetch, EventSource/WebSocket handshakes,
  prefetch/favicon, and redirect re-fetch.
- `request_navigation(webview, request)` — when tracker blocking is on,
  evaluates script/iframe main-or-subframe navigation requests with the
  current WebView URL's host as document host and resource type `Document`;
  on a match records a block with source `"navigation"` and calls
  `request.deny()`. Non-matching requests simply drop, which allows them.
  Embedder `WebView::load` bypasses this hook but is still caught by
  `load_web_resource`.
- `notify_load_status_changed(webview, status)` — `Started` kicks the
  loading sweep. `Complete` is the P0.4/P0.5 detection point: after
  checking the tab is a non-error Web tab, it may inject the one-shot
  `FENOVIA_TEST_ERROR` state; then, if the current page title is an exact
  Servo error title, it calls `handle_servo_load_error` (one-shot fallback
  or native error page) and returns. On a normal load it clears fallback
  metadata when the URL matches, refreshes title/history/window title/session
  when a non-empty page title differs from the stored title, and otherwise
  does nothing. `Stopped`/`HeadParsed` do nothing here (`Stopped` is not
  used for failures because they emit Started/URL/title/HeadParsed/Complete).
  Focus is synchronized and a redraw requested.
- `notify_url_changed(webview, url)` — resolves the WebView to a tab by ID
  and ignores it if that tab is not currently `Page::Web`. While an error is
  active it ignores URL updates (only redraws). A stale initial
  `about:blank` callback is ignored when the tab already has an HTTP(S) URL
  (racing an address-bar navigation), protecting pending navigation and
  fallback metadata. Otherwise, if the committed URL does not match the
  tracked upgraded URL, fallback metadata is cleared. On change it updates
  URL, title fallback (host) when host changed or title is empty, inserts
  history for `http`/`https` when the newest entry differs (exact URL),
  records provenance, kicks the sweep, updates title/location, saves if
  needed, and redraws.
- `notify_crashed(webview, reason, ...)` — logs to stderr and sets a native
  `PageError::crash(tab.url, tab.url, &reason)` on the tab (heading `Page
  crashed`, `Reload` action, sanitized reason detail), clears fallback
  state, hides the WebView via `sync_webview_focus`, saves the session,
  updates the window title, and redraws. Reload/Retry clears the error and
  reloads/loads the tab URL; the WebView handle stays valid and Servo
  replaces the pipeline and loads `crash.html`, overridden by the native
  error page. The synthetic `FENOVIA_TEST_ERROR=crash` path sets the same
  error state directly without invoking this callback.

`GlobalDelegate::load_web_resource(load)` routes requests that have no
WebView target (beacons, CSP reports, service-worker-originated loads) to
the same filter evaluation with source `"global"`. It has no first-party
attribution or WebView handle, so party/domain options are evaluated with
no document host; service workers are disabled by default in this build.

## Request filters (P0.3, `filters.rs`)

`FilterList` holds parsed block rules and `@@` exception rules plus
`ListStats { blocks, exceptions, user_blocks, user_exceptions, skipped }`.
Startup parses the bundled `BUNDLED_RULES` (90 unique domains: the 56 prior
tracker hosts plus 34 curated ad/analytics/social-pixel domains such as
`adform.net`, `adsafeprotected.com`, `bat.bing.com`, `ct.pinterest.com`,
`tr.snapchat.com`, `cdn.branch.io`) and then the optional user file at
`$XDG_CONFIG_HOME/fenovia/filters.txt` (fallback
`$HOME/.config/fenovia/filters.txt`, i.e. `state_path()`'s directory with
file name `filters.txt`). A missing file is silent; unreadable files and
skipped/invalid user rules log once as `[fenovia] filters: ...`; a valid
file is silent. Rule changes require restarting Fenovia.

Supported subset:

- Comments (`!`, `#`) and blank lines ignored; hosts-file lines
  (`0.0.0.0`, `127.0.0.1`, `::` followed by a domain) become `||domain^`.
- Patterns: `||` domain anchor at hostname label boundaries, `^` separator
  (end or not ASCII alphanumeric/`_`/`-`/`.`/`%`), `*` wildcard, leading
  single `|` start anchor, trailing single `|` end anchor, and literal
  substrings. Matching is case-insensitive against the canonical URL minus
  its fragment and uses a dynamic-programming byte matcher (no regex
  crate).
- Options after the last `$`: resource types `document`, `subdocument`/
  `frame`, `script`, `stylesheet`/`css`, `image`, `font`,
  `xmlhttprequest`/`xhr`, `websocket`, `media`, `ping`, `other` and
  negated `~type`; party options `third-party`/`3p`, `~third-party`/`~3p`,
  `first-party`/`1p`, `~first-party`/`~1p`; `domain=a|b|~c` (positives
  require a matching document host, negatives reject; no host makes
  positives fail). Unknown or empty options skip the whole rule. Regex
  (`/.../`) and cosmetic rules (`##`, `#@#`, `#?#`, `#$#`, `#%#`) are
  skipped and counted.
- `@@` exceptions are checked before blocks and override them; the first
  matching block rule's raw trimmed line is returned (and logged). Same-site
  is label-boundary suffix/equality (IPs are equal-only); there is no
  Public Suffix List.

Resource-type mapping from `content_security_policy::Destination`:
`Document`→Document; `Frame`/`IFrame`→Subdocument; `Script`/`Worker`/
`SharedWorker`/`ServiceWorker`/`AudioWorklet`/`PaintWorklet`→Script;
`Style`/`Xslt`→Stylesheet; `Image`→Image; `Font`→Font; `Audio`/`Video`/
`Track`→Media; `Report`→Ping; `None` with an `Upgrade: websocket` header→
WebSocket; other `None` (fetch/XHR/EventSource/beacon)→XmlHttpRequest;
`Embed`/`Object`/`Manifest`/`Json`/`Text`/`WebIdentity`→Other. Redirects
are covered only as re-fetched loads whose reported URL has the engine bug
described under "Known limitations".

Block semantics and counting: a matching request is cancelled by
`load.intercept(WebResourceResponse::new(url)).cancel()` (network error /
`Load cancelled`; main-frame embedder loads end with the host fallback
title). Cancelling classic scripts can emit Servo script-crate `ERROR`
lines on stderr and page console errors. The shield popup counter
(`blocked`) increments once per matching interception callback, keeping the
1.1.x baseline semantics and footer text (`"{n} tracker requests blocked"`,
shown only when `n > 0`, session-only). It does not dedupe requests: the
parser's speculative prefetch issues an extra fetch through the same
interceptor after the first `</script>` end tag, so the real fetch plus
prefetch each produce a genuine blocking callback and counter increment;
both must be blocked so the speculative fetch cannot leak. A first script
before the first `</script>` (for example a Google Analytics snippet) sees
one callback. `FENOVIA_SHIELD_LOG` (truthy; same parsing as `FENOVIA_STILL`;
unset silent) prints `[fenovia] shield block source=<webview|global|
navigation> host=<host> type=<Debug type> rule=<raw rule>` per callback to
stderr; default is silent. The callback exposes no request body, initiator,
or request id, and no request modification is forwarded to the network.

## Input, focus, shortcuts, IME

Mouse:

- `CursorMoved` always goes to egui for hover; if `active_web_content()`
  is true (active `Page::Web` with no active error) and the pointer is not
  over chrome/popups (`toolbar_height` and popup rects are checked), it is
  converted to a device point offset by `toolbar_height * scale` and sent
  to Servo as `MouseMove`; leaving the page sends `MouseLeftViewport`.
  On an active error page the WebView is hidden and egui receives mouse
  input for the error-card buttons.
- Pressing inside the page (`active_web_content()`) clears chrome focus
  flags, surrenders egui focus for location/search/find, and sends
  `MouseButton Down` to the active WebView, remembering
  `(WebViewId, button)`; release sends `Up` to the same WebView using the
  release-time cursor point even if the cursor moved. Pressing outside the
  page (or on internal/error pages) clears the tracking and routes through
  egui.
- Wheel over chrome (or on internal/error pages) goes to egui / internal
  page scrolling; wheel over a web page (`active_web_content()`) is
  converted to Servo `Wheel` with line deltas scaled by 76 px or pixel
  deltas. There is no touch/pinch gesture handling.
- Focus loss clears `pressed_web` and `ime_composing` and resyncs WebView
  focus.

Keyboard:

- `shortcuts::from_winit` maps pressed winit keys/modifiers to
  `shortcuts::Shortcut` and `main.rs` dispatches through `handle_shortcut`.
  Repeat events are ignored except for `ZoomIn`, `ZoomOut`, `FindNext`, and
  `FindPrev`. `Ctrl` is `Control` or, on macOS, `Command`; `Alt` is plain
  `Alt`.
- Escape is special-cased before normal shortcut dispatch: it can be
  forwarded to a focused web page when no overlay is open and egui does not
  want keyboard input, or passed to egui when egui owns keyboard input on a
  web page; otherwise `handle_shortcut(Escape)` closes menu/shield/find,
  clears location focus/dirty, surrenders egui focus for
  `findinput`/`location`/`bigsearch`, resyncs focus, and redraws.
- If egui owns the event (internal page, active error page,
  `egui_wants_keyboard`, or popup), the event goes to egui; otherwise it is
  converted by `keyutils` into a Servo `KeyboardEvent` and sent to the
  active WebView (`active_web_content()` gates forwarding). Back, Reload,
  and HardReload shortcuts/commands route to error actions when an error is
  active; Forward is ignored in error state.
- `Shortcut::HardReload` currently executes the same `webview.reload()` path
  as Reload because Servo 0.9's crate API used here exposes no cache-bypass
  option.

Find:

- The find bar is an egui popup (`find_text`). Typing or Enter emits
  `Command::Find(text)`, which evaluates `window.find(<json text>)` on the
  active WebView when `active_web_content()` is true. F3 / Shift+F3 call
  `find_in_page(backwards)`, which checks the active tab is a live Web page
  (not internal and not an error state) and evaluates
  `window.find(<json>, false, <backwards>, true)`. Web find uses
  `window.find` without extracting a match count.
- On internal pages the popup computes a case-insensitive substring count
  across that page's data as a cosmetic "N found" indicator; it does not
  scroll, highlight, or select matches.

IME:

- On web pages with no egui keyboard ownership/popups and no active error
  (`active_web_content()`), winit `Ime::Preedit` maps to Servo `Composition`
  with `Start`/`Update`/`End` state tracking; `Commit` maps to
  `ImeEvent::Commit`; `Disabled` maps to `ImeEvent::Dismissed`; `Enabled`
  is ignored. On error/internal pages egui owns IME. This is the minimal
  mapping exposed by the Servo API and does not position candidate windows
  or handle dead-key nuances.

## Repaint scheduler and liquid animation

`draw()` requests continuous repaints only when `!liquid::still()`, the
window is not minimized, and `!occluded`: it adds
`ctx.input(|i| i.predicted_dt)` (egui 0.34 subtracts `predicted_dt` from a
requested delay, so a raw 16 ms request became 0 and ran uncapped) to
`Duration::from_secs_f32(1.0 / 60.0)`. The scheduler therefore sees an
effective ~16.67 ms (60 Hz) delay. The shader is a pure function of
wall-clock `t`, viewport, pointer, and theme, so the rendered output at any
instant is unchanged. `liquid::still()` reads `FENOVIA_STILL` once
(`OnceLock`): unset, empty, `0`, `false`, `no`, and `off` are false; any
other trimmed lowercase value is true. In still mode the shader time is
fixed at `8` and the continuous 60 Hz request stops, though pending
egui/one-shot animation repaints can still run. When a loading sweep is
active in still mode, `draw()` schedules a one-shot
`request_repaint_after` for the remaining sweep duration so the 0.8 s
sweep settles deterministically instead of freezing mid-line; normal-mode
repaints also clear it.

On `WindowEvent::Occluded`, `AppState.occluded` is updated,
`sync_webview_focus()` runs, the event is forwarded to egui, and a redraw
is requested only when occlusion ends (avoiding forced redraws while
occluded). `WindowEvent::Resized` also calls `sync_webview_focus()` after
marking tabs dirty.

egui's requested repaint callback stores the earliest due time in a
`Mutex<Option<Instant>>` and notifies the repaint thread's condvar. The
thread waits on the condvar, sleeps with `wait_timeout` until the earliest
deadline, clears the deadline, and wakes the winit event loop through the
shared `EventLoopProxy`. That proxy delivers `WakerEvent`, which calls
`user_event` → `servo.spin_event_loop()`, `sync_downloads()`, and
`request_redraw()`.

If `FENOVIA_STATS` is set truthy (same parsing rules as `FENOVIA_STILL`;
unset = silent), `draw()` prints
`[fenovia] stats frames_drawn=... frames_painted=... frames_ready_active=... frames_ready_ignored=...`
to stderr every 5 seconds. `frames_drawn` counts `paint_frame()` calls,
`frames_painted` counts actual `webview.paint()` calls, and the ready
counters count accepted versus ignored `notify_new_frame_ready` callbacks.

## Background WebView throttling and occlusion

Servo 0.9 provides `WebView::show()`/`hide()` and no separate suspend API.
Per Servo engine source, `hide()` marks the WebView hidden in paint/script,
stops CSS animations and `requestAnimationFrame`, throttles timers to a
~1 Hz minimum, and makes `animating()` false; network activity and ≥1 Hz
timers continue, so it is throttling rather than full suspension.

Fenovia tracks `Tab.focused` and `Tab.shown` separately (initialized to
Servo defaults `true, true`). `sync_webview_focus()` computes
`suspended = AppState.occluded || window.is_minimized() == Some(true)`;
the desired `shown` state is `active tab && Page::Web && !suspended`, and
the desired `focused` state is `window_focused && active tab &&
Page::Web && !suspended`. It calls `WebView::show()`/`hide()` and
`set_focused()` only when a tab's state changes. When a tab becomes shown,
it marks `needs_paint` and requests a redraw, ensuring a fresh frame on
activation. Hidden tabs and WebViews behind internal/NewTab pages are
hidden even when the window is active.

`Delegate::notify_new_frame_ready` accepts a frame only for the active
tab when `page == Page::Web`, `shown` is true, and the window is neither
occluded nor minimized. Accepted callbacks set `needs_paint` (coalescing
into one paint) and redraw; all others are counted ignored and do not set
paint state or request redraw. This fixed hidden/internal WebView
frame-ready redraw storms (for example `NewTab-still` and `eight_still`
previously repainted continuously).

Residual limits: hidden WebViews still perform network requests and timers
at ≥1 Hz; the active WebView keeps running while the window is visible but
unfocused; occlusion delivery is platform/window-manager dependent;
full-window liquid on NewTab/internal pages still costs full-screen
fragment work by design; there is no reduced-motion/power-saver mode or
per-tab frame budget.

## Downloads manager

`DownloadManager` (`downloads.rs`) is owned by `AppState` and persists
`DownloadRecord { name, url, path, size, status, when }`. Status strings
observed by the UI: `downloading`, `complete`, `cancelled`, `interrupted`,
`cancelling...`, and `failed: <message>` (messages truncated to 160 chars).
Records are capped at 200: `trim_records` removes the oldest non-active
records first and preserves active ones (so all-active lists can exceed the
cap until they finish).

`start(url, when)` validates URL scheme is `http`/`https` with a host;
invalid URLs become a failed record without a thread. It chooses a unique
path under the manager directory (`$HOME/Downloads`, or `.`) by decoding
the last URL path segment with `percent_decode`, sanitizing via
`sanitize_filename`, reserving against existing files and records with
`unique_path` and numeric suffixes, inserts the record newest-first, records
a cancellation flag keyed by destination path, notifies, and spawns a
thread named `fenovia-download`.

Worker behavior:

- Creates the directory, creates a unique part file with `create_new`
  (`.`part`, `.part.1`, ...) so a stale part is never overwritten.
- Builds a ureq 3 agent with connect timeout 15 s, per-read timeout 30 s,
  receive-response timeout 30 s, a Chrome-like `Fenovia/1.1` user agent,
  `Accept: */*`, rustls with platform certificate verifier, and an
  environment proxy when available. It does not send browser cookies,
  referrer, or authentication headers.
- Reads in 64 KiB chunks; checks cancellation before and after reads; caps
  cumulative bytes at 4 GiB and fails if exceeded; writes to the part file;
  updates `size` every 256 KiB and throttles UI notifications to at most
  once per 200 ms; flushes and `sync_all`s before finishing.
- On success, renames the part file over the reserved destination only if
  the record still exists and was not marked cancel/cancelling; otherwise
  removes the part and leaves the record as cancelled (or removes it if the
  record was already removed). On cancel/failure, removes the part and
  marks the record (does not delete a previously completed destination).
- `cancel(path)` sets the flag and changes `downloading` to
  `cancelling...`; `remove(path)` deletes the record and sets its cancel
  flag, without deleting files on disk. Completion, cancellation, and
  removal all remove the cancel-map entry to avoid leaks/races.

On startup, `DownloadManager::new` converts persisted `downloading`,
`queued`, and `cancelling...` records to `interrupted`, caps to 200, and
stores recovered records back if changed. Worker progress and completion
call `notify`, which wakes the winit event loop; `user_event` calls
`sync_downloads` and redraws, so the Downloads page shows live status and
bytes. UI actions map `downloading` to Cancel and `cancelling...` plus all
other statuses to Remove. Downloads are launched from:
`navigate_active`/CLI when a URL path matches `is_download_url`, and
Ctrl+S (`Command::DownloadCurrent`) for the active web tab's URL. Ctrl+S
saves the raw HTTP response of the current URL (no JS execution/rendering);
it is not a general "Save page" snapshot. Page content/`Content-Disposition`
cannot currently trigger downloads.

## Persistence and storage

`storage.rs` centralizes paths and JSON I/O:

- `home_dir`: `$HOME`, then `$USERPROFILE`, ignoring empty values.
- `downloads_dir`: `<home>/Downloads`, fallback `.`.
- `state_path`: `$XDG_CONFIG_HOME/fenovia/state.json` if that env var is
  non-empty and set; otherwise `<home>/.config/fenovia/state.json`; if no
  home is available, `./.config/fenovia/state.json`.
- `load_json` returns `T::default()` on missing/unreadable/empty/invalid
  JSON; `try_load_json` returns `Option<T>`. On a parse error it logs the
  error and copies the bad file once to `<name>.json.corrupt` (or appends
  `.corrupt` for other extensions) if the backup does not already exist.
- `save_json` serializes pretty JSON, creates parent directories, writes a
  unique sibling temp file named `.<file>.tmp.<pid>.<nanos>` with
  `create_new` and mode `0600` on Unix, `write_all`, `sync_all`, closes it,
  and atomically renames it over the destination. On failure the temp file
  is removed; on Unix the parent directory is fsynced best-effort after the
  rename.

There is no debounce, segmentation, lockfile, or background writer: saves
happen synchronously on the event thread from `save_session` /
`update_history_title` / `sync_downloads` and the history/provenance paths.
The full state (including history/downloads/provenance) is rewritten each
time. Two processes can overwrite each other.

## Internal pages and chrome

All internal pages are native egui views routed through `Page`: `NewTab`
(`fenovia://newtab`), `Settings`, `History`, `Bookmarks`, `Downloads`,
`About`. `NewTab` is drawn with logo/wordmark/date, a search field
(searching uses the configured engine), and up to six bookmark dials. The
other pages share a centered glass card with a title, scroll offset
(`page_scroll` is driven by wheel on internal pages), and rows:

- Settings: Appearance select (Light/Dark), Search engine select (cycles
  the five engines), Show bookmarks bar toggle (subtitle "Below the address
  bar"), Restore tabs on start toggle (subtitle "Reopen your last
  session").
- History: rows show letter avatar, title, URL, and time; clicking the
  title navigates; "Clear history" clears the history array; empty state
  text.
- Bookmarks: rows with title/URL click navigation; empty state text.
- Downloads: letter avatar, name, `status · when · bytes`, destination path,
  Cancel/Remove action; empty state text.
- About: version and a short statement that pages are rendered by Servo
  in-process.

Chrome includes window controls (minimize/maximize/close) when wide,
back/forward/reload/home buttons, a 38 px omni field with search icon and
bookmark star, history/downloads buttons, shield and menu popups, an
optional bookmarks bar with clickable items, and a find popup. Menu and
shield close on outside click only (not the find popup); the find popup
closes via its close button, and Escape dismisses all popups. The tab blob
uses a 0.45 s cubic-bezier animation; the omni focus glow uses an egui animation; the loading sweep is
a 0.8 s gradient underline started on navigation/load start. The design's
`.92` popup background and lightening shadows are preserved.

## Security and privacy model

- **URL inputs**: the address allow-list and dangerous-scheme filter are in
  `url_util.rs` (see above); downloads additionally reject non-HTTP(S) URLs
  before spawning workers.
- **Filename handling**: `sanitize_filename` replaces path separators,
  control characters, and `\ / : * ? " < > | %`/dangerous punctuation with
  `_`, trims leading/trailing dots and whitespace, truncates to 120 chars
  preserving an extension of up to 20 chars when possible, replaces
  Windows reserved device stems (`CON`, `PRN`, `AUX`, `NUL`, `COM1-9`,
  `LPT1-9`) by prefixing `_`, and falls back to `download` for empty/dot
  names. Percent-decoding happens before sanitization, so `%2E%2E%2F` is
  turned into `../` and then sanitized. Unique paths avoid existing files
  and persisted records; part files use `create_new`.
- **File writes**: state writes use a 0600 temp file and atomic rename;
  downloads are limited to 4 GiB per record and are written to unique
  `.part` files before rename.
- **Shield**:
  - **Tracker/request filtering** evaluates every request exposed through
    `WebViewDelegate::load_web_resource` (source `"webview"`; main
    documents, iframes, scripts/workers, styles, images, fonts, media,
    XHR/fetch, EventSource/WebSocket handshakes, prefetch/favicon, redirect
    re-fetch), `ServoDelegate::load_web_resource` (source `"global"`;
    requests with no WebView target such as beacons, CSP reports, and
    service-worker-originated loads), and `WebViewDelegate::
    request_navigation` (source `"navigation"`; script/iframe navigations
    denied before commit). Matching requests are cancelled
    (`load.intercept(...).cancel()`, network error / `Load cancelled`), not
    answered with empty 200; cancellation is not forwarded as a request
    modification, and no request body, initiator, or request id is
    available. The static bundled list is 90 unique domains plus an
    optional user `filters.txt` loaded at startup; rule edits require a
    restart. Limits: redirect targets cannot be matched with the embedded
    API because Servo 0.9 reports the original URL for followed redirects
    (see Known limitations), parser prefetch causes duplicate per-callback
    counts, there is no Public Suffix List, regex/cosmetic rules are
    skipped, WebSocket filtering covers only the handshake, downloads
    bypass filters, service-worker loads have no first-party attribution
    (service workers are disabled by default), and cancelled classic
    scripts may emit engine/console errors.
  - **Cookie shielding** combines a `UserContentManager` `UserScript` with
    jar clearing. When enabled, `apply_shield` sees the script slot
    transition from none to present (startup with the shield on, or a
    toggle off→on), calls
    `servo.site_data_manager().clear_cookies(None)` (clearing public and
    private jars), then adds `COOKIE_SHIELD_SCRIPT`. The script expires
    existing readable `document.cookie` names for path `/` and the current
    directory (best-effort, inside `try/catch`), then overrides
    `document.cookie` to return `''` and ignore writes. Disabling removes
    the script; toggling trackers or HTTPS while cookies stay on does not
    clear the jar again. The script applies to new/reloaded documents only
    (no automatic reload). Servo 0.9 has no public HTTP Cookie/Set-Cookie
    policy or hook, no third-party cookie preference, and no response
    interception; `document.cookie` uses the engine jar with `NonHTTP`, and
    the only cookie pref is `dom_cookiestore_enabled`. HTTPS `Set-Cookie`,
    HttpOnly cookies (which remain visible to the network), and cookies set
    by XHR/Set-Cookie after the document script ran are not blocked; the
    jar is in-memory for this app and cross-process jar persistence was not
    observed.
  - **HTTPS upgrade / fallback (P0.4)** uses the shared
    `secure_navigation_target` policy (`url_util.rs`) in `new_tab` (CLI
    startup web URLs, restored-session web tabs, reopened closed tabs) and
    `navigate_active` (address bar, dials, bookmarks, history, Home/
    OpenPage, preliminary download-URL upgrade), honoring `shield_https`
    and the session-only downgraded-host set. Localhost/loopback/private
    IPv4/`::1`/`.local`/`.localhost` are excluded; upgrades drop explicit
    `:80` and preserve non-80 ports/path/query/fragment. A failed upgraded
    HTTPS load triggers a one-shot HTTP fallback on exact Servo error titles
    at `LoadStatus::Complete`, records the host as downgraded for the
    session, rewrites the newest history entry, and shows the downgrade
    only through the address bar (`http://...`). A fallback failure shows
    the native `HttpsFallbackFailed` error card (no loop). Limits:
    in-page JS navigations, iframe HTTP child navigations (mixed-content
    blocked), POST/non-GET forms, and redirect hops/subresources are not
    upgraded with Servo 0.9 embedder hooks; error detection is the exact
    title heuristic; no address-bar suggestions (P1.3).
  - **Error pages and crash recovery (P0.5)** renders a native glass card
    in the content rect for Load/Certificate/HttpsFallbackFailed/Crash,
    hides/unfocuses the WebView, routes input to egui via
    `active_web_content()`, and offers Retry/Reload plus Back (disabled
    when `can_go_back` is false). `notify_crashed` sets a native crash
    state whose Reload/Retry loads the tab URL; the WebView handle remains
    valid and Servo replaces the pipeline/`crash.html`, overridden by the
    native page. The synthetic `FENOVIA_TEST_ERROR` hook (truthy parse;
    `crash` or load) injects once at first Web `Complete` and does not
    invoke `notify_crashed` or force a real pipeline panic.
- **Isolation**: Fenovia is one native process; Servo runs in-process.
  There is no OS sandbox, per-site permission prompt model, private mode,
  extension system, or multi-instance protection. `file://` and local HTTP
  are allowed by the address filter depending on user input.
- **Process liveness**: delegate callbacks use a raw pointer to `AppState`
  that is valid only during the event loop; tab WebViews are dropped before
  `AppState` on shutdown. Renderer crashes produce the native error page
  with reload recovery instead of only a title; the synthetic crash hook
  does not exercise `notify_crashed` (real panic path not forced).

## Known limitations

The full prioritized roadmap with proposed designs and file lists is in
[UPGRADES.md](UPGRADES.md). Current behavior worth knowing:

- Performance: background WebViews are hidden and their frame-ready
  callbacks are ignored/coalesced, but Servo 0.9 has no full suspend, so
  hidden WebViews still run network requests and ≥1 Hz timers; the active
  WebView keeps running while the window is visible but unfocused. Liquid
  fragment work is scissored to the top chrome band on web pages and
  continuous repaint pacing targets 60 Hz, but full-window liquid on
  NewTab/internal pages still costs full-screen fragment work. There is
  no reduced-motion/power-saver mode or per-tab frame budget, and no
  hardware GPU/battery measurements.
- Compatibility: Servo is young; some sites will not behave as in Chromium.
  Internal pages are native egui, not web pages. The Ctrl+Shift+R /
  Shift+F5 hard-reload path is identical to reload in Servo 0.9.
- History/provenance: history dedupe is exact URL (fragments included) and
  title updates rely on title/load events; SPA `replaceState`/hash routes
  can be limited. Provenance verdict stays `UNJUDGED` and branch recording
  is empty in this release.
- Find: web find uses `window.find` without match counts; internal-page find
  is count-only and does not scroll/highlight.
- Filters/cookies (P0.3): redirect target URLs cannot be matched because
  Servo 0.9 reports the original URL with `is_redirect=true` for followed
  redirects (upstream fix needed to use `request.current_url()` in
  `request_interceptor.rs`); parser speculative prefetch invokes the
  interceptor twice for resources after the first `</script>`, and the
  counter intentionally counts per callback; there is no Public Suffix
  List; regex and cosmetic rules are skipped; list changes need a restart;
  WebSocket filtering covers only the handshake; downloads bypass filters;
  service-worker-originated loads have no first-party attribution; no
  request body/initiator/request id is available and no request
  modification is forwarded. Cookie shields are JavaScript plus jar
  `clear_cookies(None)` on enable, not an HTTP Cookie/Set-Cookie policy:
  HttpOnly cookies persist, XHR/Set-Cookie cookies after the script runs
  are not cleared, and existing documents need reload. Cancelling classic
  scripts can print Servo engine/console errors.
- HTTPS-first/error pages (P0.4/P0.5): Fenovia-controlled navigations
  (CLI/restored/reopened, address bar, dials, bookmarks, history, Home/
  OpenPage) are upgraded and get one-shot HTTP fallback + per-host session
  downgrade, but in-page JS navigations, iframe HTTP children
  (mixed-content blocked), POST/non-GET forms, and redirect/subresource
  hops are not upgraded. Error/fallback detection relies on exact Servo
  built-in error titles (`Error loading page`, `Certificate error`) at
  `LoadStatus::Complete`; `Stopped` is not used. The crash hook
  (`FENOVIA_TEST_ERROR=crash`) sets the error UI without invoking
  `notify_crashed` or forcing a real renderer panic. Downgrade is shown
  only by the address bar displaying `http://...` (no badge/chrome), the
  downgrade set is session-only, and no address-bar suggestions/autocomplete
  exists (P1.3).
- Input/accessibility: IME is minimal, accessibility relies on egui's
  defaults, there is no native context/copy/paste menu or drag-and-drop,
  and wheel/touch gesture support is limited (no pinch zoom).
- Downloads: no cookie/session/auth/referrer sharing, no
  `Content-Disposition` or web-initiated downloads, no resume, no retry
  automation. Ctrl+S saves raw URL content only.
- Settings/state: zoom is per-tab runtime state and is not restored; there
  is no address-bar suggestion/autocomplete, favicons are letter avatars, no
  reader mode, print, private mode, per-site permissions, extensions, or
  single-instance lock; state saves are synchronous and whole-file.
- Shell: native error page/crash recovery is implemented (P0.5) with
  Retry/Reload/Back, but there is no crash report/stack UI and error
  state is not persisted; no tab overflow UI (tabs shrink to fit); no
  multi-window/tab drag-out.

## Testing

Unit tests are colocated in the modules and run with:

```bash
cd shell && cargo test --offline
```

Current suite: **69 tests** — 17 filters (parser comments/hosts-file
conversion, domain anchors/spoof rejection, separators/wildcards/anchors/
case, resource-type options, party options and edge cases, domain options,
malformed/unknown option skipping, cosmetic/regex skipping, exceptions,
raw rule return, stats split, user-file missing/valid/skipped loading,
bundled list cleanliness/uniqueness/90 count, bundled fixture targets and
old tracker hosts), 18 url_util (normalization, local hosts, dangerous
schemes, search engines, host stripping, percent decoding, download
detection, filename sanitization, Windows reserved names, unique paths;
plus 6 new HTTPS-first policy tests: remote HTTP upgrade for non-80 ports
and path/query/fragment preservation, non-http schemes unchanged, shield
off unchanged, local-host exclusions, downgraded-host respect, and
`navigation_host_key` trimming/lowercasing), 5 page_error (exact Servo
error-title mapping and rejection of near misses, constructor kind/URL
preservation, headings/messages/action labels, crash-detail sanitization
and 160-char cap/ellipsis, distinct display/retry URLs), 8 storage
(roundtrip, missing/corrupt/empty, overwrite cleanup, parent dirs, path
resolution), 10 downloads (validation, recovery/cap, cancel/remove, change
detection, trimming, unique part files, cancel flag behavior, recovery of
removed/cancelled finals, filename/path helpers), 11 shortcuts (Alt, Ctrl,
bookmarks/settings, zoom, tab navigation, function keys, Escape, modifier
conflicts, macOS Command mapping, repeatability). There are no integration,
performance, or CI tests in this release; CI and a repeatable performance
baseline remain P0 items in [UPGRADES.md](UPGRADES.md).

1.3.0 (P0.4/P0.5) verification (manual fixed local proxy/CONNECT+CA fixture
in `/tmp/fenovia-p04`, fixed pages, no external network):

- `cargo check --offline --locked --all-targets`: 0 warnings;
  `cargo test --offline --locked`: **69 passed** (filters 17, url_util 18,
  page_error 5, downloads 10, shortcuts 11, storage 8); `cargo build
  --release --offline --locked`: clean; HEAD still `56f464d`.
- App-controlled HTTPS coverage: baseline **0/2** (CLI
  `http://page.test/secure.html` HTTP:80 `tls=false`; restored session
  HTTP:80 `tls=false`) → after **2/2 HTTPS:443 `tls=true`**, session state
  `https://...`; address bar was 1/1 HTTPS in both.
- Local exclusions: CLI `http://127.0.0.1:8765/light.html` and address bar
  `http://localhost:8765/light.html` stayed HTTP direct in both (no proxy/
  upgrade; titles `Light`); unit tests cover localhost/loopback/private
  IPv4/`::1`/`.local`/`.localhost`, port 80 vs 8080, and downgraded hosts.
- Fallback: baseline `http://tlsfail.test/fallback.html` upgraded, failed
  (2× CONNECT :443 `tls=true`), had no HTTP fallback/no `/fallback.html`
  GET/title `Error loading page — Fenovia`. After: 2× CONNECT :443
  `tls=true` (Servo retry) then 1× CONNECT :80 `tls=false` + HTTP GET
  `/fallback.html`, title `Fallback Page — Fenovia`, address bar/state
  `http://tlsfail.test/fallback.html`, no loop. Same-session
  `http://tlsfail.test/second.html` went HTTP GET directly with `tlsfail:443`
  CONNECT count 2→2 (**delta 0**), title `Second Page — Fenovia`. Fresh CLI
  and session-restore fallback also passed same 2× :443 + 1× :80 + HTTP GET.
- Both-fail: `http://bad.test/fail.html` after: 2× CONNECT :443 + 2×
  CONNECT :80 (bounded, no loop), native card message `The secure
  connection failed and the HTTP fallback also failed.` Baseline
  `http://bad.test` did 2× :80 only with a raw error.
- Native error pages: baseline `https://bad.test/fail.html` showed Servo
  plain-text `Error loading page — Fenovia`; after native glass card/window
  title `This page couldn't be loaded — Fenovia`, heading/URL/message/
  buttons. Direct HTTPS error card message `The page could not be loaded.
  Check the address and your connection.`, Retry + disabled Back. Baseline
  had no actions.
- Error actions (xdotool coords ~Retry(387,532), Back(472,532),
  Reload(398,532)): disabled Back on direct HTTPS error was a no-op
  (CONNECT stayed 2); Retry kept the error and CONNECT :443 went 2→4 (+2).
  History case: load `https://page.test/secure.html`, hit the bad.test
  error, click Back → `Secure Page — Fenovia` within 0.5 s, no extra
  page.test fetch, bad.test count stayed 2. Screenshots
  `after-error-https`/`after-error-fallback`/`after-error-back`/
  `synthetic-load`/`synthetic-crash` etc. identify as 1280×800.
- Synthetic hook: `FENOVIA_TEST_ERROR=load` on local light page → native
  load card; Retry → real `Light — Fenovia` (2nd GET).
  `FENOVIA_TEST_ERROR=crash` → native crash card heading `Page crashed`,
  URL, message `The page crashed while rendering. simulated renderer
  crash`, Reload + disabled Back; Reload → real `Light — Fenovia` (2nd
  GET). Hook consumed once; real `notify_crashed` not invoked.
- Engine-limited gaps: in-page JS navigation after initial HTTPS document
  stayed HTTP:80 `tls=false` (`Secure Page`); iframe child
  `http://page.test/frame-child.html` was not requested and showed
  `Blocked as mixed content` (baseline loaded it HTTP); POST form action
  `http://page.test/post-target.html` still went HTTP:80 `tls=false` with
  body `field=post-value` (`Post Target`; baseline HTTP GET+POST); redirect
  hops/subresources cannot be upgraded with real embedder hooks (Servo
  reports the original URL on redirects; no mutation/redirect hook).
- Smoke/design (fresh config, 1280×800, Xvfb/llvmpipe, `FENOVIA_STILL=1`):
  logs 0 bytes each; Settings AE=0 exact (`34c26fde…8aefc`), Web AE=0
  exact (`75fb9640…02e02`), NewTab differs only in the clock/date rect
  (1142 px, bbox x546–733 y455–467). Interaction script passed both
  scenarios rc=0 (Google, restore_tabs false, History/session,
  Light↔Settings, log 0).

1.2.0 (P0.3) verification (manual fixed local proxy/CONNECT+CA fixture, no
external network; 4-rule user list including a beacon rule; baseline
ignores user lists so the fixture differs only in the new code path):

- `cargo check --offline --locked --all-targets`: 0 warnings;
  `cargo test --offline --locked`: 58 passed; `cargo build --release
  --offline --locked`: clean/up to date.
- Fixture resources blocked, server-confirmed absent: baseline 5 → after
  14 (+9, +180%): old 5 + new curated 6 + user-list 2 (`userblock.test`,
  `allow-me.test/blocked.js`) + beacon 1 (`beacon-tracker.test` via
  `GlobalDelegate`). The exception `allow-me.test/ok.js`, allowed controls
  `page.test/app.js` and `not-a-tracker.test/ok.png`, and the redirect
  initial `/redir-pixel` reached the server. The redirect target
  `ct.pinterest.com/redirected.png` still leaked (Servo 0.9 reports the
  original URL with `is_redirect=true`).
- With `FENOVIA_SHIELD_LOG=1`: 26 `[fenovia] shield block` lines = 25
  `webview` + 1 `global` (21 Script + 4 Image + 1 XmlHttpRequest). This is
  14 distinct blocked resources with parser-prefetch duplication: 12 direct
  resources ×2 after the first `</script>` (first GA script ×1) plus the
  beacon ×1. The counter counts callbacks; the equivalent old-5 baseline
  would be 9 inferred, not logged; do not claim the popup shows 15.
- Navigation: baseline `nav.html` → `adform.net/landing.html` loaded
  (`Ad Landing — Fenovia`); after the title stays `Nav Fixture — Fenovia`,
  the server sees only page/favicon, and the log records
  `source=navigation host=adform.net type=Document rule=||adform.net^`.
  Direct main-frame `http://adform.net/landing.html`: baseline loaded;
  after server 0 requests, title `adform.net — Fenovia`, log
  `source=webview`.
- Cookies: baseline `/cookies.html` → `/cookie-check.png` sent
  `Cookie: netcookie=1` (no jscookie). After: no Cookie header (netcookie
  cleared by the script at document start, jscookie never set). A
  supplemental `Set-Cookie: onlyhttp=1; HttpOnly` fixture still sent
  `Cookie: onlyhttp=1` (engine limitation). `clear_cookies(None)` startup/
  toggle behavior is implemented but not externally observable with the
  in-memory jar.
- Smoke/design (fresh config, 1280×800, Xvfb/llvmpipe, `FENOVIA_STILL=1`):
  newtab/settings/web captures rc=0, app logs 0 bytes. Settings AE=0 and
  sha256 `34c26fde…58aefc` identical to baseline; Web AE=0 and sha256
  `75fb9640…5f902` identical to baseline; NewTab differs only in the
  clock/date rect (1078 changed pixels, bbox x564–732 y455–467), so all
  liquid/UI pixels are identical. The xdotool interaction pass passed both
  scenarios with empty logs (search_engine Google, restore_tabs false,
  History title/session, tab-switch titles).

1.1.1 verification (historical, manual, software GL under Xvfb/llvmpipe on a shared
2-vCPU host, `FENOVIA_STILL=1` unless noted):

- Pixel proof at 1280×800: baseline → 1.1.1 Settings is AE=0 with
  identical sha256 (`34c26fde...aefc`); Web differs only in a 357×2 strip
  at y97–98 (714 pixels, the fixed frozen loading sweep); NewTab differs
  only in the 186×13 clock/date rect at x547 y455 (1075 changed pixels
  total, all within the clock rect). P0.1 reference → P0.2 is Settings/Web
  AE=0 and NewTab differs only in the clock rect, so P0.2 is
  pixel-identical for the design.
- Paired A/B (baseline rebuilt from `cec179a` vs final, alternating order,
  2 reps, 4 s settle / 10 s window; final frame counts via `FENOVIA_STATS`):
  `eight_liquid` CPU/frame 60.78 → 27.49 ms (-54.8%) and fps 18.55 →
  38.89 (+109.7%); `one_light_liquid` 48.82 → 27.73 ms/frame (-43.2%)
  and fps 14.75 → 26.39 (+79.0%); `newtab_liquid` full-screen liquid
  79.22 → 79.87 ms/frame (+0.8%, unchanged); `eight_still` 0.723 → 0
  cores / 12.54 fps → 0 frames, `newtab_still` 0.746 → 0 cores /
  9.45 fps → 0 frames; all still configs 0.0000 cores in 3/3 unpaired
  reps. Caveats: shared-host load drifted in the unpaired 6-config matrix
  (e.g. `one_light_liquid` mean -12.8% but median +22%), and on this
  oversubscribed host a free-running loop saturates ~one core; do not
  generalize matrix deltas or claim hardware GPU/battery results.
- Headless xdotool interaction verified persisted Settings search
  engine and restore-tabs changes, Ctrl+L + typed `fenovia://history`
  opening History, and URL/title tab switching with empty logs (0 bytes).
- `cargo check --offline --locked --all-targets` and
  `cargo build --release --offline --locked`: 0 warnings;
  `cargo test --offline --locked`: 42 passed.

Headless GUI smoke is the manual `scripts/smoke-xvfb.sh` helper
(`xvfb-run`, `xdotool`, ImageMagick `import`, throwaway config dir,
`FENOVIA_STILL=1`, software GL at 1280×800): it waits for the Fenovia
window, captures a screenshot, and surfaces any non-empty log. The
`docs/native-1.1.0-newtab.png` and `docs/native-1.1.0-settings.png`
captures (filenames retain the 1.1.0 layout; the layout and design are
unchanged in 1.2.0) verified the liquid shader compiles and renders with an
empty log; the 1.2.0 smoke runs also exited 0 at 1280×800 with empty logs
(see the 1.2.0 verification above). The script still forces
`FENOVIA_STILL`, does not assert on images or interactions, and there is
no CI workflow yet.
