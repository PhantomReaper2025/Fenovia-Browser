# Changelog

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
