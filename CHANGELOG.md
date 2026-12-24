# Changelog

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
