# Changelog

## Unreleased — pixel-for-pixel native UI

Phantom: "check ui folder... I need that for the browser in rust...
pixel for pixel." The egui chrome had the right palette and the
wrong everything else. Rebuilt against `ui/index.html` value-for-value:

- Liquid background is now his WebGL shader itself, ported to a glow
  PaintCallback (pointer ripple, same time base, light-theme
  invert+hue-rotate at .45) — was static painted blobs.
- Full dark/light token set (strip, omni, pop, selects), Outfit
  embedded at 400/500/600/700, text inputs vertically centred.
- Sliding blob tab (ears, .45s cubic-bezier(.3,1.5,.5,1)), omni
  focus glow + loading sweep, floating 270px menu/shield pops and
  the find pill — were full-height side panels at the wrong width.
- New-tab hero (float animation, clamp() wordmark, tabular clock),
  blob-radius dials, glass page cards with his .item rows, custom
  violet checkboxes/selects, <700px responsive rules, and every
  icon traced from his SVG paths including window controls.
- Popups use their .92 background; glass shadows softened so the
  light theme doesn't band.
- Packaging icon regenerated from `ui/logo.svg`: 512×512 with a
  transparent background (was a stale redraw on an opaque ink square).
- `docs/` screenshots recaptured from the running native UI (new
  tab, settings, light+menu, shield); `screenshots/` remain the
  design reference frames.
- Chrome state is snapshotted per frame: the old menu/shield code
  borrowed Chrome mutably across clicks and could panic.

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
