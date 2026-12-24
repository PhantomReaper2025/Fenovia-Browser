# Fenovia architecture

This document describes release **1.1.0** (2026-12-24). Fenovia is Verdvia's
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
│        │        ├── WebView per tab, WebViewDelegate (Delegate)                 │
│        │        ├── UserContentManager (document.cookie blocker script)         │
│        │        └── offscreen GL render → window GL context                     │
│        │                                                                        │
│        ├── downloads.rs  DownloadManager (worker threads, ureq+rustls)          │
│        └── storage.rs    atomic JSON state (state.json)                         │
└─────────────────────────────────────────────────────────────────────────────────┘
```

Modules:

- `main.rs` — window/event loop, `AppState`, `Tab`, `Chrome`, `Persisted`,
  commands, Servo delegate, chrome/internal-page drawing, input/focus/IME
  routing, CLI handling.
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
- `url_util.rs` — address normalization, search engines, tracker host
  matching, download-URL detection, percent-decoding, filename sanitization
  and unique paths.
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
4. `UserContentManager` is created and `apply_shield()` adds the cookie
   script if enabled.
5. With no CLI URLs: if `restore_tabs` is false or the saved session is
   empty, one New tab is opened; otherwise each saved entry is reopened as
   a native page or web tab, and `session_active` is restored. With CLI
   URLs: each argument is normalized; download-extension URLs open a
   Downloads tab and start a download; `fenovia://...` internal addresses
   open that native page; everything else opens a web tab.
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

- The background layer gets `liquid::paint` with the full rect, palette
  ink, light flag, shader time (`t + 8`, or frozen at `8` in still mode),
  and normalized pointer position. `liquid.rs` compiles/links a GLSL
  `#version 150 core` program once per thread-local GL context (a simple
  full-screen triangle; vertex `in vec2 a`, explicit
  `out vec4 frag_color` instead of WebGL-style `attribute`/`precision
  mediump`/`gl_FragColor`) because surfman/servo-paint-api creates an
  OpenGL 3.2 core profile, and draws with uniforms `r`, `m`, `t`, `l`;
  uniform locations are cached when the program is built and failed builds
  are memoized per thread after deleting shaders/program/VAO/buffer. Light
  mode mixes the shader's invert/hue-rotate result at 0.45. If shader setup
  fails it logs and skips drawing.
- Chrome is drawn in egui: tab strip (52 px), toolbar (56 px), optional
  bookmarks bar (33 px), floating menu and shield popups (270 px), a
  dynamic-width find popup (~218 px + hit text), and internal pages. Layout
  is manual with absolute rects and `<700px` rules.
- If the active tab is `Page::Web`, `paint_webview` computes the content
  rect in physical pixels from the egui `pixels_per_point`, resizes the
  WebView when the size changed, applies the tab's zoom if it differs from
  `webview.page_zoom()`, and calls `webview.paint()` into the offscreen
  context only when `tab.needs_paint` (or a size change) is set, presenting
  that offscreen context. It then adds a background-layer `PaintCallback`
  that calls `render_to_parent_callback()` to blit the offscreen image into
  the parent window under the egui chrome.
- Native internal pages (`NewTab`, `Settings`, `History`, `Bookmarks`,
  `Downloads`, `About`) are pure egui; they are not Servo documents and do
  not require a WebView. `Page::from_address` maps `fenovia://...` strings to
  these variants. Each tab still owns an initialized WebView used when the
  tab switches to a web URL.

Only the active tab is painted into the visible content rect. Background
tabs remain alive; `notify_new_frame_ready` sets `needs_paint` on the
matching tab and requests a redraw even for background tabs, so background
work can still wake the UI loop. Background tab content is not painted until
activated.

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
  `visible`, pixel `size`.
- `Chrome`: location text plus `location_dirty`, focus request flags for
  location/new-tab search/find, `search_text`, `find_text`, popup open
  booleans and rects, `toolbar_height`, blob animation state, loading sweep
  start, internal-page scroll and content height.
- `AppState`: window, Servo, offscreen context, `DownloadManager`, egui,
  `RefCell<Vec<Tab>>`, active index, chrome, persisted state, current
  modifiers and cursor, `UserContentManager`, cookie script handle,
  session-only `blocked: Cell<u64>` (tracker request count), closed flag,
  window focus flag, `pressed_web: Option<(WebViewId, ServoMouseButton)>`,
  `pointer_in_page`, `ime_composing`.

`sync_chrome_location` only updates the address bar when `location_dirty` is
false. Blurring the location field clears dirty and restores the current
tab's URL/address. `sync_webview_focus` gives focus only to the active web
tab when the window is focused; it calls `webview.set_focused(...)` on
changes. Window title is `"<active tab title> — Fenovia"` when a title
exists, otherwise `Fenovia`.

## Commands and navigation

UI interactions push `Command` values, applied after the draw pass:

- `Navigate(address)` → `navigate_active`; `NewTab`; `CloseTab(index)`;
  `ReopenClosedTab`; `CycleTab(delta)`; `ActivateTab(index)`;
  `Back`/`Forward`/`Reload`/`HardReload` (reload is the same call for both);
  `Home`; `ToggleBookmark`; `OpenPage(Page)`; window minimize/maximize/
  close/fullscreen; `ToggleTheme`; `ToggleBookmarksBar`;
  `ToggleRestoreTabs`; `CycleSearchEngine`; `Find(text)`;
  `DownloadCurrent`; `CancelDownload(path)`; `RemoveDownload(path)`;
  `ClearHistory`; `Zoom(factor)`; `ZoomReset`; `ShieldChanged`.

`apply` excludes a small set of transient commands from `save_session`
(find, zoom/reset, back/forward/reload, download cancel/remove,
minimize/maximize/fullscreen); everything else, including `WindowClose`,
triggers `save_session`.

`navigate_active` is the central in-window navigation path:

1. `url_util::normalize_address(address, search_engine)`.
2. If the HTTPS shield is on, parse the result; for `http` URLs whose host
   is not `is_local_host`, set scheme to `https` and drop an explicit `:80`
   port.
3. If `is_download_url` matches the path's last segment against the known
   extension list, start a download and navigate to `fenovia://downloads`.
4. If the address is a `fenovia://` internal page, switch the active tab's
   `page`/`title` without loading a WebView URL.
5. Otherwise parse the URL, switch the tab to `Page::Web`, set URL and a
   host-derived title, call `webview.load(url)`, reapply non-default zoom,
   and record provenance.
6. Clear dirty/overlay/scroll state, kick the loading sweep, sync focus and
   title, request a redraw.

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

## Servo delegate

`Delegate(*const AppState)` implements `servo::WebViewDelegate`; the raw
pointer is safe only because `AppState` lives for the whole event loop and
callbacks run while it is alive. Callbacks:

- `notify_new_frame_ready(webview)` — marks that tab `needs_paint = true`
  and requests a redraw (not filtered by active tab).
- `notify_page_title_changed(webview, title)` — for non-empty titles on a
  `Page::Web` tab, stores the title, updates the matching history entry's
  title, updates the window title, and redraws.
- `load_web_resource(webview, load)` — if tracker blocking is on and the
  request is not for the main frame and the host matches
  `is_tracker_host`, increments the session-only blocked counter, builds an
  empty `WebResourceResponse` for the URL, intercepts and finishes the load,
  and returns. Otherwise the load is left to continue normally.
- `notify_load_status_changed(webview, status)` — `Started` kicks the
  loading sweep; `Complete` refreshes title/history when a Web tab's page
  title is non-empty and differs from the stored title, updates the window
  title, and saves the session; `Stopped`/`HeadParsed` do nothing here.
  Focus is synchronized and a redraw requested.
- `notify_url_changed(webview, url)` — resolves the WebView to a tab by ID
  and ignores it if that tab is not currently `Page::Web` (prevents a
  background/hidden WebView from polluting state). On change it updates
  URL, title fallback (host) when host changed or title is empty, inserts
  history for `http`/`https` when the newest entry differs (exact URL),
  records provenance, kicks the sweep, updates title/location, saves if
  needed, and redraws.
- `notify_crashed(webview, reason, ...)` — logs to stderr, sets the tab
  title to `Page crashed`, updates the window title, and redraws. There is
  no error page or recovery workflow yet.

## Input, focus, shortcuts, IME

Mouse:

- `CursorMoved` always goes to egui for hover; if the active page is Web
  and the pointer is not over chrome/popups (`toolbar_height` and popup
  rects are checked), it is converted to a device point offset by
  `toolbar_height * scale` and sent to Servo as `MouseMove`; leaving the
  page sends `MouseLeftViewport`.
- Pressing inside the page clears chrome focus flags, surrenders egui focus
  for location/search/find, and sends `MouseButton Down` to the active
  WebView, remembering `(WebViewId, button)`; release sends `Up` to the
  same WebView using the release-time cursor point even if the cursor
  moved. Pressing outside the page clears the tracking and routes through
  egui.
- Wheel over chrome (or on internal pages) goes to egui / internal page
  scrolling; wheel over a web page is converted to Servo `Wheel` with
  line deltas scaled by 76 px or pixel deltas. There is no touch/pinch
  gesture handling.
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
- If egui owns the event (internal page, `egui_wants_keyboard`, or popup),
  the event goes to egui; otherwise it is converted by `keyutils` into a
  Servo `KeyboardEvent` and sent to the active WebView.
- `Shortcut::HardReload` currently executes the same `webview.reload()` path
  as Reload because Servo 0.9's crate API used here exposes no cache-bypass
  option.

Find:

- The find bar is an egui popup (`find_text`). Typing or Enter emits
  `Command::Find(text)`, which evaluates `window.find(<json text>)` on the
  active WebView. F3 / Shift+F3 call `find_in_page(backwards)`, which checks
  the active tab is Web and evaluates
  `window.find(<json>, false, <backwards>, true)`. Web find uses
  `window.find` without extracting a match count.
- On internal pages the popup computes a case-insensitive substring count
  across that page's data as a cosmetic "N found" indicator; it does not
  scroll, highlight, or select matches.

IME:

- On web pages with no egui keyboard ownership/popups, winit `Ime::Preedit`
  maps to Servo `Composition` with `Start`/`Update`/`End` state tracking;
  `Commit` maps to `ImeEvent::Commit`; `Disabled` maps to
  `ImeEvent::Dismissed`; `Enabled` is ignored. This is the minimal mapping
  exposed by the Servo API and does not position candidate windows or
  handle dead-key nuances.

## Repaint scheduler and liquid animation

`draw()` calls `ctx.request_repaint_after(Duration::from_millis(16))` when
`!liquid::still()` and the window is not minimized, keeping the liquid and
egui animations around 60 fps. `liquid::still()` reads `FENOVIA_STILL` once
(`OnceLock`): unset, empty, `0`, `false`, `no`, and `off` are false; any
other trimmed lowercase value is true. In still mode the shader time is
fixed at `8` and the 16 ms polling stops.

egui's requested repaint callback stores the earliest due time in a
`Mutex<Option<Instant>>` and notifies the repaint thread's condvar. The
thread waits on the condvar, sleeps with `wait_timeout` until the earliest
deadline, clears the deadline, and wakes the winit event loop through the
shared `EventLoopProxy`. That proxy delivers `WakerEvent`, which calls
`user_event` → `servo.spin_event_loop()`, `sync_downloads()`, and
`request_redraw()`. Minimize/window focus only affect this gating via
`is_minimized`; no GPU throttling exists beyond the still/minimized gate.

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
  - Tracker blocking is a static host/suffix list applied only to
    non-main-frame loads passed to the WebView delegate's
    `load_web_resource`; it answers with an empty 200 and counts in a
    session-only counter. It misses service workers/non-WebView loads and
    has no filter-list updates.
  - Cookie blocking adds a `UserScript` overriding `document.cookie` to
    empty/no-op for new documents, independent of network `Set-Cookie`,
    HTTP-only cookies, or existing documents.
  - HTTPS upgrade runs only in `navigate_active` for non-local HTTP URLs
    and skips localhost/loopback/private IPv4/`::1`/`.local`/`.localhost`;
    no upgrade applies to CLI startup URLs, in-page navigations, redirects,
    or restored HTTP tabs, and there is no fallback.
- **Isolation**: Fenovia is one native process; Servo runs in-process.
  There is no OS sandbox, per-site permission prompt model, private mode,
  extension system, or multi-instance protection. `file://` and local HTTP
  are allowed by the address filter depending on user input.
- **Process liveness**: delegate callbacks use a raw pointer to `AppState`
  that is valid only during the event loop; tab WebViews are dropped before
  `AppState` on shutdown. Crashes set a tab title and are otherwise not
  recovered.

## Known limitations

The full prioritized roadmap with proposed designs and file lists is in
[UPGRADES.md](UPGRADES.md). Current behavior worth knowing:

- Performance: background tabs stay alive and can animate/load; background
  frame-ready callbacks request redraws; the liquid shader runs full-window
  at ~60 fps even under opaque web content unless frozen/minimized; no
  throttling, suspension, or frame-cost budgeting.
- Compatibility: Servo is young; some sites will not behave as in Chromium.
  Internal pages are native egui, not web pages. The Ctrl+Shift+R /
  Shift+F5 hard-reload path is identical to reload in Servo 0.9.
- History/provenance: history dedupe is exact URL (fragments included) and
  title updates rely on title/load events; SPA `replaceState`/hash routes
  can be limited. Provenance verdict stays `UNJUDGED` and branch recording
  is empty in this release.
- Find: web find uses `window.find` without match counts; internal-page find
  is count-only and does not scroll/highlight.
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
- Shell: no error/recovery page beyond a crashed title; no tab overflow UI
  (tabs shrink to fit); no multi-window/tab drag-out.

## Testing

Unit tests are colocated in the modules and run with:

```bash
cd shell && cargo test --offline
```

Current suite: 42 tests — 8 storage (roundtrip, missing/corrupt/empty,
overwrite cleanup, parent dirs, path resolution), 13 url_util
(normalization, local hosts, dangerous schemes, search engines, host
stripping, percent decoding, tracker matching, download detection, filename
sanitization, Windows reserved names, unique paths), 10 downloads
(validation, recovery/cap, cancel/remove, change detection, trimming,
unique part files, cancel flag behavior, recovery of removed/cancelled
finals, filename/path helpers), 11 shortcuts (Alt, Ctrl, bookmarks/settings,
zoom, tab navigation, function keys, Escape, modifier conflicts, macOS
Command mapping, repeatability). There are no integration, performance, or
CI tests in this release; CI and baseline measurement are P0 items in
[UPGRADES.md](UPGRADES.md).

Headless GUI smoke is the manual `scripts/smoke-xvfb.sh` helper
(`xvfb-run`, `xdotool`, ImageMagick `import`, throwaway config dir,
`FENOVIA_STILL=1`, software GL at 1280×800): it waits for the Fenovia
window, captures a screenshot, and surfaces any non-empty log. The
`docs/native-1.1.0-newtab.png` and `docs/native-1.1.0-settings.png`
captures verified the liquid shader compiles and renders with an empty
log; the script does not yet assert on images or interactions.
