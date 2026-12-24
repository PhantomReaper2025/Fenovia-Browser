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

Release **1.1.1** (2026-12-24), a patch on 1.1.0 adding background
WebView throttling/frame coalescing and lower liquid-background cost with
`FENOVIA_STATS` diagnostics and no UI/design changes. See
[CHANGELOG.md](CHANGELOG.md) for what changed and
[docs/UPGRADES.md](docs/UPGRADES.md) for the honest, prioritized roadmap.
The Resident panel and dial UI from 1.0.0 were removed in 1.0.1; this
repository ships the browser shell and the persisted records intended for
later Verdvia integration.

![Fenovia new tab, native](docs/native-newtab.png)

![Fenovia new tab, headless Xvfb capture (1.1.0 layout)](docs/native-1.1.0-newtab.png)
![Fenovia settings, headless Xvfb capture (1.1.0 layout)](docs/native-1.1.0-settings.png)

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
- **Five search engines**: DuckDuckGo (default), Google, Bing, Brave, and
  Startpage; cycle from Settings.
- **Per-tab native page zoom**: `WebView::set_page_zoom`, 0.3–3.0, with
  Ctrl+=/Ctrl++, Ctrl+-, and Ctrl+0 reset.
- **Find bar**: `window.find` on web pages (next/previous), substring count
  on internal pages, F3/Shift+F3.
- **Privacy shield**: tracker subresource requests intercepted, page cookie
  writes shadowed with a `UserScript`, and non-local HTTP upgraded to HTTPS
  on in-window navigation. The shield popup footer shows the session's
  blocked tracker request count only when the count is greater than zero.
  Details and limits below.
- **Downloads**: background-threaded downloads to `~/Downloads` with
  progress bytes, cancel/remove, interrupted-record recovery, atomic
  `.part` rename, timeouts, a browser-like user agent, filename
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
- Cookie blocking is JavaScript-level `document.cookie` shadowing, not
  network `Set-Cookie` filtering, and only affects documents created while
  enabled.
- Tracker blocking uses a static host list, misses non-WebView loads/service
  workers, and answers intercepted requests with an empty 200.
- HTTPS upgrade is applied only in the in-window navigation path for
  non-local hosts; it is not applied to CLI startup URLs, in-page links,
  redirects, or restored HTTP tabs, and there is no HTTPS→HTTP fallback.
- Downloads do not share the browser's cookies/session/auth, do not handle
  `Content-Disposition`, and are not initiated from page content by Servo.
- No address-bar suggestions/autocomplete, native context or copy/paste
  menus, drag-and-drop, favicons (letter avatars are used), reader mode,
  per-site permissions, private mode, extension support, print, or
  single-instance lock.
- Find on internal pages is a cosmetic count only; web find reports no hit
  count. No crash recovery/error page beyond a "Page crashed" title.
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
  become searches. A URL whose path
  ends in a known download extension (`.zip`, `.pdf`, `.tar.gz`, `.iso`,
  `.mp4`, etc.) starts a download and opens the Downloads page.
- `FENOVIA_STILL=1` freezes the liquid shader and stops the continuous
  ~60 Hz repaint loop for screenshots; values `0`, `false`, `no`, `off`,
  and empty are treated as false. Pending egui/one-shot repaints (including
  a loading sweep settling) can still run.
- `FENOVIA_STATS=1` prints `[fenovia] stats frames_drawn=...
  frames_painted=... frames_ready_active=... frames_ready_ignored=...`
  to stderr every 5 seconds; truthy parsing matches `FENOVIA_STILL`, and
  it is silent when unset.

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

- **Block trackers** intercepts non-main-frame requests whose host matches
  the static tracker-host list (`is_tracker_host`: exact host or subdomain),
  answers with an empty 200 response, and increments an in-memory session
  counter shown in the shield popup. It does not cover non-WebView loads or
  service workers, does not provide filter-list subscriptions, and the
  counter resets when Fenovia restarts.
- **Block page cookies** adds a `UserScript` that redefines
  `document.cookie` to an empty getter and no-op setter. It is JavaScript
  only, not network-level `Set-Cookie` blocking, and applies only to
  documents created while enabled; reload existing pages to apply it.
- **Upgrade to HTTPS** rewrites `http` to `https` for non-local hosts in the
  in-window navigation path (`navigate_active`), skipping localhost,
  loopback/private IPv4, `::1`, `.local`, and `.localhost`. It is not a
  general navigation policy: CLI startup URLs, in-page links, redirects, and
  restored HTTP tabs are not upgraded, and there is no fallback if HTTPS is
  unavailable.
- Not implemented: private mode, per-site permissions, OS sandboxing,
  extension support, reader mode, print, native context/copy menus, and
  drag-and-drop. See [docs/UPGRADES.md](docs/UPGRADES.md).

## Persistence

- State file: `$XDG_CONFIG_HOME/fenovia/state.json` when
  `XDG_CONFIG_HOME` is non-empty; otherwise
  `<home>/.config/fenovia/state.json`, where `<home>` is `$HOME` if set and
  non-empty, then `$USERPROFILE` (falling back to
  `./.config/fenovia/state.json` if neither is set).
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
- There is no single-instance lock; do not run two Fenovia processes against
  the same state file (the last writer wins).

## Project layout

| Path | Purpose |
|---|---|
| `shell/src/main.rs` | Window/event loop, app state, commands, Servo delegate, background WebView visibility/focus throttling, frame-ready filtering, `FENOVIA_STATS`, chrome and internal-page drawing, input/focus/IME routing, CLI |
| `shell/src/liquid.rs` | GLSL liquid background ported from the design via glow `PaintCallback`, with visible-rect scissor clipping |
| `shell/src/theme.rs` | Dark/light tokens, Outfit loading, painting helpers, logo/favicon/chrome primitives |
| `shell/src/icons.rs` | Chrome icons traced from `ui/index.html` SVG paths |
| `shell/src/keyutils.rs` | winit→keyboard-types conversion, adapted from Servoshell (MPL-2.0) |
| `shell/src/storage.rs` | Config/downloads paths, atomic JSON persistence, corrupt backup |
| `shell/src/url_util.rs` | Address normalization, five search engines, tracker hosts, download-URL detection, filename sanitization/percent-decoding |
| `shell/src/downloads.rs` | Threaded download manager, cancellation, progress, unique `.part` files, record recovery |
| `shell/src/shortcuts.rs` | Pure keyboard shortcut mapping and repeatability |
| `shell/Cargo.toml` | Crate metadata, version 1.1.1, dependencies |
| `flake.nix` | Nix package and dev shell for Verdvia/NixOS |
| `packaging/` | Desktop entry, icon, `install.sh` |
| `scripts/fetch-servo.sh` | Legacy pinned Servo binary fetch from the pre-native shell |
| `scripts/smoke-xvfb.sh` | Headless Xvfb screenshot smoke helper (throwaway config dir, `FENOVIA_STILL=1`) |
| `ui/index.html`, `ui/logo.svg` | Phantom's design spec and Fenovia mark |
| `docs/` | Architecture, upgrades, and captured native screenshots |
| `screenshots/` | Phantom's original design reference frames |
| `NOTICE.md`, `LICENSE` | Attribution and MIT license |

## Testing

```bash
cd shell && cargo test --offline
```

There are 42 unit tests: 13 in `url_util.rs`, 11 in `shortcuts.rs`, 10 in
`downloads.rs`, and 8 in `storage.rs`.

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
layout: both runs exited 0 with empty logs (filenames retained; the 1.1.1
design is pixel-identical). A manual Xvfb + xdotool interaction pass also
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
- [CHANGELOG.md](CHANGELOG.md) — release history; 1.1.1 is current.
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
