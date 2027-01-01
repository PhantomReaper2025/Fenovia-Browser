<p align="center"><img src="ui/logo.svg" width="96" alt="Fenovia logo"></p>

# Fenovia Browser

**The window-way out of Verdvia.**

Fenovia is the browser of [Verdvia](https://github.com/PhantomReaper2025/Verdvia),
the AI-native operating system built for two first-class users: the human at
the desktop, and the Resident — Verdvia's built-in AI. Fenovia is the window
they share: one native Rust surface embedding the Servo engine, wrapped in
Phantom's liquid-glass interface.

The name: *fenestra* (window) + *via* (way). Verdvia is the system.
Fenovia is its window.

Release **1.3.0** (2026-12-24), adding P0.4 and P0.5: HTTPS-first
navigations for all Fenovia-controlled entry points (CLI startup, restored
session, reopened tabs, address bar/dials/bookmarks/history/Home) with a
bounded one-shot HTTPS→HTTP fallback, a session-only per-host downgrade,
and a native in-content error page with Retry/Reload and Back plus crash
recovery. It also adds a synthetic error hook (`FENOVIA_TEST_ERROR`) for
testing those states. P0.1/P0.2 background throttling/liquid work and P0.3
request filters/cookie hardening are unchanged. There are no chrome or
internal-page design changes and the 1.1.0 layout screenshot filenames are
retained. Scope note: in the roadmap order the next P0 items after P0.3
were P0.4/P0.5; address-bar suggestions is P1.3 and is **not** part of this
release. See [CHANGELOG.md](CHANGELOG.md) for what changed and
[docs/UPGRADES.md](docs/UPGRADES.md) for the honest, prioritized roadmap.
The Resident panel and dial UI from 1.0.0 were removed in 1.0.1; this
repository ships the browser shell and the persisted records intended for
later Verdvia integration.

![Fenovia new tab, native](docs/native-newtab.png)

![Fenovia new tab, headless Xvfb capture (1.1.0 layout; UI unchanged in 1.3.0)](docs/native-1.1.0-newtab.png)
![Fenovia settings, headless Xvfb capture (1.1.0 layout; UI unchanged in 1.3.0)](docs/native-1.1.0-settings.png)

## Unreleased hardening work

This development patch makes HTTP fallback an explicit, one-time choice
after a failed HTTPS upgrade, never an automatic downgrade on certificate
errors. It also prevents two processes from writing the same profile and
adds a lightweight core-test CI workflow. The address bar now ranks local
bookmarks and history while typing, with keyboard and mouse selection.
The 1.3.0 release history below
describes the previous behavior. The full Linux/Servo release build and
94 application tests pass on the developer's Linux build environment;
graphical integration testing remains required before release.

## Engine

Fenovia renders with **[Servo](https://github.com/servo/servo)**, the
independent, Rust-native web engine — not Chromium, not WebKit. Servo 0.9
runs **in-process** in the Rust shell (the crates.io `servo` crate with the
`webgl` feature): pages paint into an offscreen GL context and are composited
under the native egui chrome in the same window. The shell uses winit 0.30,
egui 0.34/egui_glow 0.34, and ureq 3 with rustls for downloads. Servo is
MPL-2.0; Fenovia's own code is MIT. See [NOTICE.md](NOTICE.md) and
[LICENSE](LICENSE).

## Features — what works today

- **Native liquid-glass chrome**: Phantom's `ui/index.html` design ported
  value-for-value to egui — GLSL liquid background with pointer ripple,
  embedded Outfit 400/500/600/700, sliding blob tabs, omni focus glow and
  loading sweep, glass menu/shield/find popups, dark/light tokens, and
  <700px responsive rules.
- **Tabs and navigation**: tabs with close, active tab focus/paint sync,
  back/forward/reload/home, address-bar search, bookmarks bar + star,
  session restore, closed-tab stack (20 entries, Ctrl+Shift+T), loading
  sweep, address-bar revert on blur, page title in the window title.
- **Address suggestions (unreleased)**: while editing the address bar,
  up to eight local history/bookmark matches appear in a native popup.
  Up/Down selects, Enter opens the selected result (otherwise normal
  navigation/search), Escape dismisses, and a mouse click opens a row.
  Credential-bearing URLs are excluded; no remote suggestion requests.
  Ranking/controller tests pass; graphical interaction tests are pending.
- **Five search engines**: DuckDuckGo (default), Google, Bing, Brave, and
  Startpage; cycle from Settings.
- **Per-tab native page zoom**: `WebView::set_page_zoom`, 0.3–3.0, with
  Ctrl+=/Ctrl++, Ctrl+-, and Ctrl+0 reset.
- **Find bar**: `window.find` on web pages (next/previous), substring count
  on internal pages, F3/Shift+F3.
- **Privacy shield**: request filters match bundled and user-supplied
  domain/URL rules across WebView loads, global loads (beacons/CSP/service
  workers) and script/iframe navigations, cancelling matched requests;
  cookie shielding expires readable cookies and shadows
  `document.cookie` with jar clearing when enabled; non-local HTTP is
  upgraded to HTTPS by the shared HTTPS-first policy on all
  Fenovia-controlled navigations (CLI startup, restored/reopened tabs,
  address bar, dials, bookmarks, history, Home) with an explicit one-time
  HTTP fallback option on generic upgrade failure (not certificate errors). The shield popup footer
  shows the session's blocked callback count only when it is greater than
  zero, and `FENOVIA_SHIELD_LOG=1` logs block details. Syntax, coverage, and
  engine limits below.
- **HTTPS-first navigation and fallback (P0.4)**: `url_util.rs` exposes a
  shared `secure_navigation_target` policy (localhost/loopback/private
  IPv4/`::1`/`.local`/`.localhost` excluded; explicit `:80` dropped;
  non-80 ports/path/query/fragment preserved). Failed upgraded HTTPS loads
  detected by Servo error titles at `LoadStatus::Complete` show a warning.
  A generic load error can offer "Open insecure HTTP once"; certificate
  errors offer only Retry/Back. HTTP requires explicit consent for that
  navigation and does not create a host-wide bypass. A failed HTTP attempt
  shows the native fallback-failed card. Remaining engine
  limits: in-page JS navigations, iframe HTTP children (mixed-content
  blocked), POST forms, and redirects/subresources are not upgraded.
- **Native error pages and crash recovery (P0.5)**: load/certificate/
  fallback-failed/crash failures draw an in-content glass card with the
  URL, message, Retry/Reload pill, and Back pill (disabled when unavailable)
  using the existing design language; no toolbar changes. The WebView is
  hidden/unfocused and egui owns input while the error is shown. Renderer
  crashes become a native `Page crashed` state that Reload/Retry recovers
  by reloading the tab URL. `FENOVIA_TEST_ERROR=load|crash` injects a
  one-shot synthetic state for testing (does not force a real pipeline
  panic or invoke `notify_crashed`).
- **Downloads**: background-threaded downloads to `~/Downloads` with
  progress bytes, cancel/remove, interrupted-record recovery, atomic
  `.part` publication without overwriting existing files, timeouts, a browser-like user agent, filename
  sanitization/percent-decoding, and a 4 GiB cap. Ctrl+S saves the current
  page URL's raw response (not a JS-rendered snapshot); known download
  extensions also trigger the manager.
- **Internal pages**: New tab, Settings, History (with titles and Clear
  history), Bookmarks, Downloads, About — all drawn natively by egui.
- **Persistence**: atomic pretty-printed JSON at `state.json` with 0600
  temp files on Unix and `.corrupt` backup on parse failure.
- **Background throttling and lower liquid cost (1.1.1)**: only the active
  web tab is shown/focused; hidden tabs and internal-page WebViews are
  hidden and their frame-ready callbacks are ignored/coalesced, so idle
  windows stop repainting from background pages. The liquid shader
  scissor-clips fragment work to the top chrome band when opaque web
  content covers the page, and continuous pacing targets 60 Hz (compensating
  egui's `predicted_dt` subtraction). `FENOVIA_STATS=1` prints frame
  counters to stderr; still-mode loading sweeps settle via a one-shot
  repaint. No UI or design pixels changed.
- **Packaging**: `flake.nix` (Nix package + dev shell), desktop entry, icon,
  and `packaging/install.sh`.

## Not yet implemented

Fenovia does not claim these; they are tracked in
[docs/UPGRADES.md](docs/UPGRADES.md):

- Background WebViews are throttled/hidden, not suspended: Servo 0.9 has
  no full suspend API, so hidden tabs still run network requests and timers
  at a ~1 Hz minimum; the active WebView keeps running while the window is
  visible but unfocused. There is no reduced-motion/power-saver mode or
  per-tab frame budget.
- The full-window liquid shader runs over the full rect on NewTab/internal
  pages (only web pages are scissored to the top chrome band), and
  hardware GPU/battery costs have not been measured (measurements are
  software GL under Xvfb on a shared host).
- Cookie shielding is JavaScript plus cookie-jar clearing when enabled, not
  network `Set-Cookie` filtering: Servo 0.9 exposes no HTTP cookie policy
  hook, so HttpOnly cookies persist, cookies set by XHR/Set-Cookie after the
  document script runs are not cleared, and existing documents need reload.
- Request filtering uses Servo 0.9's delegation hooks: redirect target URLs
  cannot be matched (the callback reports the original URL with
  `is_redirect=true`), parser speculative prefetch produces duplicate
  per-callback counts, there is no Public Suffix List, regex/cosmetic rules
  are skipped, list edits need a restart, WebSocket filtering covers only
  the handshake, downloads bypass filters, service-worker-originated loads
  have no first-party attribution, and cancellation can emit script
  console/engine errors. There is no request body/initiator/request id or
  request modification.
- HTTPS-first upgrade covers Fenovia-controlled navigations (CLI startup
  web URLs, restored/reopened tabs, address bar, dials, bookmarks, history,
  Home/OpenPage, and preliminary download-URL checks) with local/private
  exclusions and an explicit one-time HTTP fallback option; **not** in-page
  JS navigations, iframe HTTP children (blocked as mixed content),
  POST/non-GET forms, or redirect/subresource hops. Error/fallback detection
  uses exact Servo built-in error titles at `LoadStatus::Complete`; this
  remains a heuristic, not a complete transport security policy.
- Downloads query Servo's cookie jar for the exact request URL on the
  original host, stopping cookie forwarding after a cross-host redirect.
  HTTPS-to-HTTP and credential-bearing redirects are refused. Completion
  uses a same-directory hard link before removing the part file, so a file
  created after reservation is never overwritten (filesystems without
  hard-link support report a failure). They still do not share general authentication/referrer headers, handle
  `Content-Disposition`, or receive page-initiated downloads from Servo.
- No native context or copy/paste menus, drag-and-drop, favicons (letter avatars are used), reader mode,
  per-site permissions, private mode, extension support, print, or
  second-instance URL handoff.
- Find on internal pages is a cosmetic count only; web find reports no hit
  count. Crash recovery/error page UI is implemented (P0.5), but there is
  no crash report/stack UI and error state is not persisted; the synthetic
  crash hook does not exercise the real `notify_crashed` panic path.
- IME mapping is minimal; accessibility is limited to egui's built-in
  behavior; wheel/touch gestures are limited.
- SPA/hash-route history uses exact-URL dedupe and title events only.

## Build

### Nix

```bash
nix build                 # package, desktop entry, and icon
nix run . -- https://servo.org
nix develop               # rustc, cargo, rust-analyzer + all build deps
```

### Manual toolchain

Requirements: Rust stable, clang/lld (or a working linker), pkg-config,
cmake, python3, autoconf2.13, yasm/nasm, a display server (X11 or Wayland)
with EGL/OpenGL, and the native libraries Servo needs. On Debian/Ubuntu:

```bash
sudo apt-get install build-essential clang lld libclang-dev cmake pkg-config \
  python3 autoconf2.13 yasm nasm libssl-dev libdbus-1-dev \
  libfontconfig1-dev libfreetype6-dev libglib2.0-dev \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  libgstreamer-plugins-bad1.0-dev libx11-dev libxkbcommon-dev \
  libwayland-dev libegl1-mesa-dev libgl1-mesa-dev libunwind-dev \
  libudev-dev
```

Then build the shell (first build compiles Servo; roughly 18 minutes on the
build VM):

```bash
cd shell
cargo build --release --locked
./target/release/fenovia
```

Install for the current user (builds release and installs the binary,
desktop entry, and icon):

```bash
./packaging/install.sh
```

This installs `~/.local/bin/fenovia`,
`~/.local/share/applications/fenovia.desktop`, and the 512×512 icon.

## Run and CLI

```text
fenovia [-h|--help] [-V|--version] [--new-tab] [URL ...]
```

- Multiple URLs open in separate tabs.
- With no URL, Fenovia restores the saved session only when **Restore tabs
  on start** is enabled (default) and the saved session is non-empty;
  otherwise it opens a New tab.
- `--new-tab` with no URL opens a New tab instead of restoring a session.
  `--new-tab` alongside URLs does not add an extra tab.
- Unknown options beginning with `-` are ignored.
- Address-bar/CLI input is normalized: empty input becomes
  `fenovia://newtab`. Allowed schemes (`http`, `https`, `fenovia`, `file`,
  `about`) are lowercased and pass through unchanged, including `://` URLs
  that contain spaces (there is no host validation, so `http://` itself
  passes through); `http`/`https` without `//` search. Other input containing
  whitespace, and unrecognized input, search with the configured engine; bare
  hosts default to `https://`, while localhost/loopback/private
  IPv4/`::1`/`.local`/`.localhost` default to `http://` and keep IPv6
  brackets. Dangerous schemes (`javascript:`,
  `data:`, `mailto:`, `blob:`, `ftp:`, `sms:`, `tel:`, `ws:`, `wss:`,
  `view-source:`, browser-extension schemes, etc.) are never navigated; they
  become searches. Fenovia-controlled HTTP(S) navigations then pass the
  shared HTTPS-first policy described under the shield below. A URL whose
  path ends in a known download extension (`.zip`, `.pdf`, `.tar.gz`,
  `.iso`, `.mp4`, etc.) starts a download and opens the Downloads page.
- `FENOVIA_STILL=1` freezes the liquid shader and stops the continuous
  ~60 Hz repaint loop for screenshots; values `0`, `false`, `no`, `off`,
  and empty are treated as false. Pending egui/one-shot repaints (including
  a loading sweep settling) can still run.
- `FENOVIA_STATS=1` prints `[fenovia] stats frames_drawn=...
  frames_painted=... frames_ready_active=... frames_ready_ignored=...`
  to stderr every 5 seconds; truthy parsing matches `FENOVIA_STILL`, and
  it is silent when unset.
- `FENOVIA_SHIELD_LOG=1` prints one
  `[fenovia] shield block source=<webview|global|navigation> host=<host>
  type=<Debug type> rule=<raw rule>` line per matching interception
  callback; truthy parsing matches `FENOVIA_STILL`, and it is silent when
  unset.
- `FENOVIA_TEST_ERROR` enables a one-shot synthetic error state for
  testing: unset, empty, `0`, `false`, `no`, and `off` disable it;
  case-insensitive `crash` shows the native `Page crashed` card, other
  truthy values show the native load error card. It injects on the first
  Web `LoadStatus::Complete` and is consumed once so Retry/Reload loads the
  real page. It sets the error UI directly and does not invoke
  `notify_crashed` or force a renderer panic.

## Keyboard shortcuts

`Ctrl` below also maps from `Command` on macOS in `shortcuts.rs`; `Alt` is
unchanged. Key repeats are accepted only for zoom and find next/previous.

| Shortcut | Action |
|---|---|
| Alt+T | New tab |
| Alt+W | Close tab |
| Alt+F | Find in page |
| Alt+L | Focus address bar (selects all) |
| Alt+Left / Alt+Right | Back / forward |
| Alt+Home | Home (New tab) |
| Ctrl+T | New tab |
| Ctrl+Shift+T | Reopen closed tab (up to 20) |
| Ctrl+W | Close tab |
| Ctrl+L | Focus address bar (selects all) |
| Ctrl+F | Find in page |
| Ctrl+D | Toggle bookmark for current web page |
| Ctrl+R | Reload |
| Ctrl+Shift+R | Hard reload (currently same Servo reload path; Servo 0.9 lacks a cache-bypass flag) |
| Ctrl+H | History |
| Ctrl+J | Downloads |
| Ctrl+Shift+B | Toggle bookmarks bar |
| Ctrl+Shift+O | Bookmarks |
| Ctrl+, | Settings |
| Ctrl+S | Save current web page URL response to Downloads |
| Ctrl+= or Ctrl++ | Zoom in |
| Ctrl+- | Zoom out |
| Ctrl+0 | Reset zoom to 100% |
| Ctrl+Tab / Ctrl+PageDown | Next tab |
| Ctrl+Shift+Tab / Ctrl+PageUp | Previous tab |
| F3 / Shift+F3 | Find next / previous (web pages) |
| F5 / Shift+F5 | Reload / hard reload (currently same path) |
| F11 | Toggle fullscreen |
| Escape | Dismiss popups/find bar/focus; forward to the web page when appropriate |

Settings exposes Appearance (Dark/Light), Search engine, Show bookmarks bar,
and Restore tabs on start. The shield popup exposes Block trackers, Block
page cookies, and Upgrade to HTTPS; all toggles persist.

## Privacy shield — behavior and limits

- **Block trackers** uses the request filter engine (`shell/src/filters.rs`)
  with a bundled curated offline list of 90 unique domains (the 56 previous
  tracker hosts plus 34 ad/analytics/social-pixel domains such as
  `adform.net`, `adsafeprotected.com`, `bat.bing.com`, `ct.pinterest.com`,
  `tr.snapchat.com`, and `cdn.branch.io`). It evaluates every request
  reachable through `WebViewDelegate::load_web_resource` (main documents,
  iframes, scripts/workers, styles, images, fonts, media, XHR/fetch,
  EventSource/WebSocket handshakes, prefetch/favicon, redirect re-fetch),
  `ServoDelegate::load_web_resource` via `GlobalDelegate` (beacons, CSP
  reports, service-worker-originated loads with no WebView attribution),
  and `WebViewDelegate::request_navigation` (script/iframe navigations,
  denied before commit). Matching requests are **cancelled**
  (`load.intercept(WebResourceResponse::new(url)).cancel()`, a network
  error / `Load cancelled`), not answered with an empty 200. Main-frame
  embedder loads are also cancelled on a match (title falls back to the
  host). The session-only counter increments once per matching callback
  (the footer text and popup are unchanged) and resets on restart;
  `FENOVIA_SHIELD_LOG=1` logs each block. List changes require a restart.
- **User list**: put rules in `$XDG_CONFIG_HOME/fenovia/filters.txt`
  (fallback `$HOME/.config/fenovia/filters.txt`, the same directory as
  `state.json`). Supported ABP/uBO subset: `!`/`#` comments, hosts-file
  lines (`0.0.0.0`/`127.0.0.1`/`:: domain` → `||domain^`), `||` domain
  anchors at hostname label boundaries, `^` separator, `*` wildcard,
  leading/trailing single `|` anchors, literal substrings, case-insensitive
  matching on the canonical URL minus fragment, and options after the last
  `$` for resource types (`document`, `subdocument`/`frame`, `script`,
  `stylesheet`/`css`, `image`, `font`, `xmlhttprequest`/`xhr`, `websocket`,
  `media`, `ping`, `other`, and `~type`), party
  (`third-party`/`3p`, `~third-party`/`~3p`, `first-party`/`1p`,
  `~first-party`/`~1p`), and `domain=a|b|~c` include/exclude rules.
  Unknown/empty options skip the whole rule; regex (`/.../`) and cosmetic
  rules (`##`/`#@#`/`#?#`/`#$#`/`#%#`) are skipped and counted; `@@` exceptions
  override blocks. A missing file is silent; read errors and skipped user
  rules log once as `[fenovia] filters: ...`; a valid file is silent.
  There is no Public Suffix List (same-site is label-boundary suffix/
  equality, IPs equal-only) and no filter auto-update.
- **Filter limitations (Servo 0.9)**: redirect target URLs cannot be
  matched — the redirect fetch re-enters the interceptor but Servo 0.9
  reports the original URL with `is_redirect=true` (fixture redirect target
  leaked; needs an upstream fix to use `request.current_url()`). Parser
  speculative prefetch re-fetches resources after the first `</script>`
  through the same interceptor, so one resource can generate two block
  callbacks and the counter intentionally counts both (the speculative
  fetch must also be blocked); a first script before the first `</script>`
  gets one callback. Downloads bypass filters, service-worker-originated
  loads lack first-party attribution, WebSocket filtering covers only the
  handshake, and there is no request body/initiator/request id or request
  modification. Cancelling classic scripts can emit Servo script-crate
  `ERROR` lines on stderr and page console errors.
- **Block page cookies** combines a `UserContentManager` `UserScript` with
  jar clearing. When the shield transitions off→on (startup with it enabled
  or a toggle), `apply_shield` calls
  `servo.site_data_manager().clear_cookies(None)` (clearing public and
  private jars) and adds `COOKIE_SHIELD_SCRIPT`. The script expires existing
  readable `document.cookie` names for path `/` and the current directory,
  then overrides `document.cookie` to return `''` and ignore writes;
  disabling removes it. It applies to new/reloaded documents (no automatic
  reload). This is not an HTTP `Set-Cookie` hook: Servo 0.9 exposes no
  public HTTP cookie policy/response interception or third-party cookie
  preference (`document.cookie` uses the engine jar with `NonHTTP`), so
  HttpOnly cookies persist and cookies set by XHR/Set-Cookie after the
  document script ran are not cleared. The jar is in-memory for this app;
  cross-process jar persistence was not observed.
- **Upgrade to HTTPS** uses the shared policy in `url_util.rs`:
  `SecureTarget { url, upgraded }`, `navigation_host_key`, and
  `secure_navigation_target(url, shield_https, downgraded_hosts)`. It is
  applied in `new_tab` (CLI startup web URLs, restored-session web tabs,
  reopened closed tabs) and `navigate_active` (address bar, new-tab dials,
  bookmarks, history, Home/OpenPage, preliminary download-URL check/start),
  plus retry of error pages. It upgrades only `http` when the shield is
  on, skipping localhost/loopback/private IPv4/`::1`/`.local`/`.localhost`
  hosts; upgrades drop explicit `:80` and preserve non-80 ports/path/query/
  fragment; non-http/https and shield-off URLs are unchanged. The shell
  does not retain session-wide downgrade exceptions. When an upgraded
  HTTPS navigation fails with a generic load error, the warning card may
  offer the exact credential-free original HTTP URL as a secondary action.
  Certificate failures never offer this action. Retry goes through
  HTTPS-first, and selecting HTTP opens that URL once; a second failure
  shows the fallback-failed card without looping. Remaining limits: in-page JS
  navigations, iframe HTTP children (Servo shows `Blocked as mixed
  content`), POST/non-GET forms, and redirect/subresource hops are not
  upgraded.
- **Error pages / crash recovery**: `page_error.rs` models
  `ErrorKind { Load, Certificate, HttpsFallbackFailed, Crash }` and
  `PageError { url, retry_url, kind, detail }`; failures detected at
  `LoadStatus::Complete` (or `notify_crashed`) show a native in-content
  card with heading, URL, message, violet Retry/Reload pill, and Back pill
  disabled when `can_go_back()` is false. The WebView is hidden/unfocused
  while an error is shown (`active_web_content()` gates mouse/keyboard/
  IME/wheel/find/zoom), the liquid shader uses the full window on the
  error page, and Retry clears the error/fallback state, reapplies the
  shared policy to `retry_url`, and loads it. Crash detail is sanitized
  (control chars/newlines collapsed, 160-char cap with `…`). The
  `FENOVIA_TEST_ERROR` hook tests the UI path without forcing a real
  panic.
- Not implemented: private mode, per-site permissions, OS sandboxing,
  extension support, reader mode, print, native context/copy menus,
  and drag-and-drop. See
  [docs/UPGRADES.md](docs/UPGRADES.md).

## Persistence

- State file: `$XDG_CONFIG_HOME/fenovia/state.json` when
  `XDG_CONFIG_HOME` is non-empty; otherwise
  `<home>/.config/fenovia/state.json`, where `<home>` is `$HOME` if set and
  non-empty, then `$USERPROFILE` (falling back to
  `./.config/fenovia/state.json` if neither is set). The optional filter
  list is read-only at startup from the same directory as `state.json`:
  `$XDG_CONFIG_HOME/fenovia/filters.txt` (or the fallback directory).
- Downloads directory: `<home>/Downloads` using the same `$HOME` then
  `$USERPROFILE` home resolution (falls back to the current directory when
  no home is available). Removing a record in the UI does not delete the
  downloaded file.
- Writes are crash-safe: serialize pretty JSON, write a unique sibling temp
  file created with `create_new` and mode `0600` on Unix, `sync_all`, then
  atomically rename over the state file; the parent directory is fsynced
  best-effort on Unix. Parse failures on load back up the file once to
  `state.json.corrupt`, print an error, and continue with defaults.
- Stored state includes session tab URLs and active index, closed-tab stack
  (cap 20), bookmarks (default set of five, no cap), history entries with
  titles (cap 200), provenance records (cap 300, verdict starts
  `UNJUDGED`), theme, bookmarks-bar visibility, restore-tabs flag, search
  engine, shield toggles, downloads (runtime cap 200 preserving active
  records; startup truncates loaded records to the first 200 before
  recovery, so records beyond 200 are dropped),
  and a legacy `dial` string retained in the schema with no current UI.
- A process-wide OS advisory lock on `profile.lock` now protects the
  state file from concurrent Fenovia writers. A second process using the
  same profile exits with a clear error; URL handoff is not yet implemented.
  The lock file remains on disk and the OS releases its lock on process
  exit, including a crash.

## Project layout

| Path | Purpose |
|---|---|
| `shell/src/main.rs` | Window/event loop, app state, commands, Servo delegates (WebView + global), filter/cookie-shield integration, shared HTTPS-first policy application + explicit one-time HTTP fallback, native error page/crash recovery, background WebView visibility/focus throttling, frame-ready filtering, `FENOVIA_STATS`/`FENOVIA_SHIELD_LOG`/`FENOVIA_TEST_ERROR`, chrome and internal-page/error-page drawing, input/focus/IME routing, CLI |
| `shell/src/liquid.rs` | GLSL liquid background ported from the design via glow `PaintCallback`, with visible-rect scissor clipping |
| `shell/src/theme.rs` | Dark/light tokens, Outfit loading, painting helpers, logo/favicon/chrome primitives |
| `shell/src/icons.rs` | Chrome icons traced from `ui/index.html` SVG paths |
| `shell/src/keyutils.rs` | winit→keyboard-types conversion, adapted from Servoshell (MPL-2.0) |
| `shell/src/storage.rs` | Config/downloads paths, atomic JSON persistence, corrupt backup |
| `shell/src/profile_lock.rs` | OS advisory profile lock preventing concurrent writers |
| `shell/core-check/` | Engine-independent test harness for URL, storage, filters, suggestions and error state |
| `shell/src/url_util.rs` | Address normalization, five search engines, download-URL detection, filename sanitization/percent-decoding, local-host detection, shared HTTPS-first `SecureTarget`/`secure_navigation_target` policy |
| `shell/src/page_error.rs` | `ErrorKind`/`PageError` model, exact Servo error-title mapping, headings/messages/actions, crash-detail sanitization |
| `shell/src/filters.rs` | Request filter engine: 90-domain bundled list, ABP/uBO subset parser/matcher, options/exceptions, user `filters.txt` loader, stats |
| `shell/src/downloads.rs` | Threaded download manager, cancellation, progress, unique `.part` files, record recovery |
| `shell/src/shortcuts.rs` | Pure keyboard shortcut mapping and repeatability |
| `shell/src/suggest.rs` | Local ranked omnibox suggestions and selection controller |
| `shell/Cargo.toml` | Crate metadata, version 1.3.0, dependencies (`content-security-policy = "0.9"` for filter destination mapping) |
| `flake.nix` | Nix package and dev shell for Verdvia/NixOS |
| `packaging/` | Desktop entry, icon, `install.sh` |
| `scripts/fetch-servo.sh` | Legacy pinned Servo binary fetch from the pre-native shell |
| `scripts/smoke-xvfb.sh` | Headless Xvfb screenshot smoke helper (throwaway config dir, `FENOVIA_STILL=1`) |
| `ui/index.html`, `ui/logo.svg` | Phantom's design spec and Fenovia mark |
| `docs/` | Architecture, upgrades, and captured native screenshots |
| `screenshots/` | Phantom's original design reference frames |
| `NOTICE.md`, `LICENSE` | Attribution and MIT license |

## Testing

Engine-independent checks can run without compiling Servo:

```bash
cargo +1.101.0 test --manifest-path shell/core-check/Cargo.toml --locked
```

The following still requires the full Servo toolchain:

```bash
cd shell && cargo test --offline
```

There are **69** unit tests: 17 in `filters.rs`, 18 in `url_util.rs`,
5 in `page_error.rs`, 10 in `downloads.rs`, 11 in `shortcuts.rs`, and 8
in `storage.rs`.

### 1.3.0 HTTPS-first/error-page verification

Fixed local proxy/CONNECT+CA fixture in `/tmp/fenovia-p04` (fixed pages, no
external network):

- App-controlled HTTPS coverage: baseline **0/2** (CLI
  `http://page.test/secure.html` HTTP:80 `tls=false`; restored session
  HTTP:80 `tls=false`) → after **2/2 HTTPS:443 `tls=true`** with session
  state `https://...`. Address bar was already 1/1 HTTPS both.
- Local exclusions: CLI `http://127.0.0.1:8765/light.html` and address bar
  `http://localhost:8765/light.html` stayed HTTP direct in both (no
  proxy/upgrade; titles `Light`).
- Fallback: baseline `http://tlsfail.test/fallback.html` upgraded, failed
  (2× CONNECT :443), had no HTTP fallback/no `/fallback.html` GET, title
  `Error loading page — Fenovia`. After: 2× CONNECT :443 then 1× CONNECT
  :80 + HTTP GET `/fallback.html`, title `Fallback Page — Fenovia`,
  address bar/state `http://tlsfail.test/fallback.html`, no loop. Same-
  session `http://tlsfail.test/second.html` went HTTP GET directly with
  `tlsfail:443` CONNECT count 2→2 (**delta 0**), title `Second Page —
  Fenovia`. Fresh CLI and session-restore fallback passed the same
  2× :443 + 1× :80 + HTTP GET.
- Both-fail: `http://bad.test/fail.html` did 2× CONNECT :443 + 2× CONNECT
  :80 (bounded, no loop) and showed native message `The secure connection
  failed and the HTTP fallback also failed.`; baseline did 2× :80 only.
- Native error pages: baseline `https://bad.test/fail.html` showed Servo
  plain-text `Error loading page — Fenovia`; after showed the native glass
  card/window title `This page couldn't be loaded — Fenovia`, URL,
  message, and actions (`The page could not be loaded. Check the address
  and your connection.`, Retry + disabled Back). Disabled Back was a
  no-op (CONNECT stayed 2); Retry kept the error and CONNECT :443 went
  2→4 (+2). History case: load `https://page.test/secure.html`, hit the
  bad.test error, click Back → `Secure Page — Fenovia` within 0.5 s, no
  extra page.test fetch, bad.test count stayed 2. Saved screenshots
  `after-error-https`, `after-error-fallback`, `after-error-back`,
  `synthetic-load`, and `synthetic-crash` identify as 1280×800.
- Synthetic hook: `FENOVIA_TEST_ERROR=load` → native load card, Retry →
  real `Light — Fenovia` (2nd server GET); `FENOVIA_TEST_ERROR=crash` →
  `Page crashed` card with message `The page crashed while rendering.
  simulated renderer crash`, Reload + disabled Back, Reload → real `Light —
  Fenovia` (2nd GET). Consumed once; real `notify_crashed` was not invoked.
- Engine-limited gaps: in-page JS navigation stayed HTTP:80 `tls=false`;
  iframe child HTTP was not requested and showed `Blocked as mixed
  content`; POST form stayed HTTP:80 with body `field=post-value`;
  redirect hops/subresources cannot be upgraded with Servo 0.9 rules/
  embedder hooks.
- Smoke/design: fresh config logs 0 bytes at 1280×800; Settings AE=0 exact
  (`34c26fde…8aefc`), Web AE=0 exact (`75fb9640…02e02`), NewTab differs
  only in the clock/date rect (1142 px, bbox x546–733 y455–467);
  interaction script rc=0 in both scenarios. See
  [CHANGELOG.md](CHANGELOG.md) and
  [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for full details and
  limits.

### 1.2.0 shield verification

A fixed local proxy/CONNECT+CA fixture (no external network, 4-rule user
list including a beacon rule) measured distinct server-confirmed blocked
resources rising from 5 in the baseline to **14** (+9, +180%): old 5 + new
curated 6 + user-list 2 + beacon 1. The user-list exception
`allow-me.test/ok.js`, allowed controls, and the redirect initial request
reached the server as intended; the redirect target
(`ct.pinterest.com/redirected.png`) still leaked because Servo 0.9 reports
the original URL with `is_redirect=true` for followed redirects.
`FENOVIA_SHIELD_LOG=1` produced 26 callback log lines (25 `webview` +
1 `global`; 21 Script + 4 Image + 1 XmlHttpRequest) for the 14 distinct
blocked resources due to parser-prefetch duplication, and the counter
intentionally counts callbacks. Script navigation to
`adform.net/landing.html` was denied (`source=navigation`, title stayed
`Nav Fixture — Fenovia`); a direct main-frame load was cancelled
(`source=webview`, server saw 0 requests, title `adform.net — Fenovia`).
Cookie fixture `/cookies.html` → `/cookie-check.png`: baseline sent
`Cookie: netcookie=1`; after, no Cookie header (readable Set-Cookie cleared
at document start, `jscookie` never set), while a supplemental `HttpOnly`
cookie still sent `Cookie: onlyhttp=1`. Fresh-config smoke captures at
1280×800 exited 0 with 0-byte logs; Settings and Web are AE=0 with
identical sha256 to the baseline (`34c26fde…58aefc` and `75fb9640…5f902`),
NewTab differs only in the clock/date rect (1078 px, bbox x564–732
y455–467), and the xdotool interaction pass passed both scenarios with
empty logs. `cargo check --offline --locked --all-targets` had 0 warnings,
`cargo test --offline --locked` passed 58 tests, and the release build was
clean. See [CHANGELOG.md](CHANGELOG.md) and
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for full details and limits.

### 1.1.1 performance and pixel verification

`FENOVIA_STATS=1` prints per-session frame counters every 5 seconds
(`frames_drawn`, `frames_painted`, `frames_ready_active`,
`frames_ready_ignored`) and is silent when unset. In still-mode captures at
1280×800 (Xvfb/llvmpipe, `FENOVIA_STILL=1`), baseline → 1.1.1 Settings is
AE=0 with identical sha256; the Web page differs only in a 357×2
loading-sweep strip that the one-shot settle removed, and NewTab differs
only in the clock/date rect. Paired A/B measurements (2 reps, shared
2-vCPU software GL) reduced CPU per rendered frame on web pages by
~43–55% and raised fps ~80–110%, while still configs went from ~0.7–0.75
cores to 0 cores / 0 frames. These are noisy shared-host software-GL
numbers, not hardware GPU/battery results; the full 6-config matrix and
caveats are in [CHANGELOG.md](CHANGELOG.md). There is no automated
performance or CI harness yet.

Headless screenshot smoke test (requires `xvfb-run`, `xdotool`, ImageMagick
`import`, and a built release binary):

```bash
scripts/smoke-xvfb.sh docs/native-1.1.0-newtab.png
scripts/smoke-xvfb.sh docs/native-1.1.0-settings.png fenovia://settings
```

The helper runs with a throwaway config dir, `FENOVIA_STILL=1`, and
software GL under Xvfb + llvmpipe at 1280×800, waits for the Fenovia
window, captures a root screenshot, and prints any non-empty Fenovia log.
The `docs/native-1.1.0-*` captures were taken with it against the 1.1.0
layout: both runs exited 0 with empty logs (filenames retained; the design
is pixel-identical in 1.1.1, 1.2.0, and 1.3.0, with only the clock/date
rect differing). A manual Xvfb + xdotool interaction pass also
verified real input routing:
clicking the Settings search-engine control persisted `"search_engine": "Google"`,
clicking the Restore-tabs checkbox persisted `"restore_tabs": false`, and
Ctrl+L followed by typing `fenovia` + colon + `//history` replaced the
selected URL (no Ctrl+A) and opened History with state session
`["fenovia://history"]`, window title `History — Fenovia`, and an empty log.
There is no CI workflow or automated interaction test script yet; CI
automation is a P0 item in [docs/UPGRADES.md](docs/UPGRADES.md).

## Docs and credits

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — current single-process
  architecture, rendering path, state, Servo delegate, downloads,
  persistence, security model, and limitations.
- [docs/UPGRADES.md](docs/UPGRADES.md) — prioritized P0–P3 roadmap with
  problems, proposed designs, files, risk, and impact.
- [CHANGELOG.md](CHANGELOG.md) — release history; 1.3.0 is current.
- [NOTICE.md](NOTICE.md) / [LICENSE](LICENSE) — attribution and MIT terms.

Fenovia stands on [Servo](https://github.com/servo/servo),
[egui/egui_glow](https://github.com/emilk/egui), and
[winit](https://github.com/rust-windowing/winit). `shell/src/keyutils.rs`
is adapted from Servoshell's `keyutils.rs` under MPL-2.0, and the
window/event-loop structure follows Servo's `winit_minimal` example; see
[NOTICE.md](NOTICE.md).

![Settings, native](docs/native-settings.png)
![Light theme with menu, native](docs/native-light-menu.png)
![Privacy shield, native](docs/native-shield.png)
