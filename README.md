<p align="center"><img src="ui/logo.svg" width="96" alt="Fenovia logo"></p>

# Fenovia Browser

**The window-way out of Verdvia.**

Fenovia is the browser of [Verdvia](https://github.com/PhantomReaper2025/Verdvia),
the AI-native operating system built for two first-class users: the human at
the desktop, and the Resident — Verdvia's built-in AI — operating the same
system natively. One surface, shared, instead of the AI scraping screenshots
from outside a browser it does not own.

The name: *fenestra* (window) + *via* (way). Verdvia is the system.
Fenovia is its window.

![Fenovia rendering servo.org](docs/screenshot.png)

## Engine

Fenovia renders with **[Servo](https://github.com/servo/servo)**, the
independent, Rust-native web engine — not Chromium, not WebKit. The engine
runs as a separate process across a typed boundary: the untrusted web stays
on the far side, and what crosses into the interface is the rendered page.
The Fenovia window itself is Servo showing the interface.

Pinned engine: **Servo v0.9.0** (x86_64 Linux), fetched and checksum-verified
by `scripts/fetch-servo.sh`. Servo is MPL-2.0; Fenovia's own code is MIT.

## Status — v0.3.0 native build in progress, honest limits

Working today, on the build VM:

- **Native Rust shell** (`shell/`): Servo 0.9 embedded in-process, real
  browser window — links click, pages scroll, keyboard reaches the page.
  Proven: servo.org → click "Download" → servo.org/download/ inside
  Fenovia (`docs/native.png`). Chrome (tabs/address bar) is the next
  milestone; until it lands, the interface below remains the face.

- The liquid-glass interface: top tabs with sliding highlight, animated
  WebGL background, glass panels, bookmarks bar, menu, privacy shield,
  find in page, dark and light themes
- Real navigation: address bar, search, back/forward, history, bookmarks —
  web pages rendered by Servo and shown in the interface, with a render cache
- New tab page, settings, downloads, about (`fenovia://…` pages)

Not yet, and not claimed:

- In-page link clicking and form interaction — pages arrive as rendered
  surfaces until the shell embeds Servo natively (roadmap step 1)
- Privacy shield switches are visual only until they gate the engine
- Tabs, history, and bookmarks reset on restart
- In the Servo window, light-theme icons stay light (Servo ignores CSS
  inside SVG); dark theme is exact

## Run it

```bash
./scripts/fetch-servo.sh          # pinned Servo engine, checksum-verified
sudo apt-get install libgstreamer1.0-0 \
  libgstreamer-plugins-base1.0-0 libgstreamer-plugins-bad1.0-0
python3 fenovia.py                # opens the Fenovia window (Servo)
python3 fenovia.py --serve-only   # or serve the UI at 127.0.0.1:8377
```

Requirements: Python 3.10+, standard library only. Set `FENOVIA_SERVO` to
use a Servo binary from somewhere else.

| Shortcut | Action |
|---|---|
| Alt+T | New tab |
| Alt+W | Close tab |
| Alt+F | Find in page |
| Alt+L | Select address bar |

## Layout

```
shell/                 native Rust shell embedding Servo (the real browser)
fenovia.py             0.2 local host: serves the UI, renders via Servo (retiring)
ui/index.html          the interface (single file, no build step)
ui/logo.svg            the Fenovia mark
scripts/fetch-servo.sh pinned engine fetch + checksum verification
docs/ARCHITECTURE.md   the boundary and where this goes
docs/screenshot.png    Fenovia 0.2.0 rendering servo.org, captured from Servo
screenshots/           interface design shots (new tab, settings, light, shield)
```

![New tab](screenshots/01-new-tab.png)
![Settings](screenshots/02-settings.png)
![Light theme with menu](screenshots/03-light-menu.png)
![Privacy shield](screenshots/04-shield.png)

## Roadmap

1. **Native Servo embedding** — in-page links, forms, live interaction;
   the shell and engine become one Rust binary.
2. **Branching tabs** — fork a line of browsing, compare branches,
   promote or discard, exactly like Verdvia state.
3. **Resident in the page** — the AI reads and acts through the typed
   surface under the autonomy dial; every action judged, every claim sourced.
4. **Provenance that compounds** — every page recorded with its source,
   building a per-source trust history the judge can actually use.
