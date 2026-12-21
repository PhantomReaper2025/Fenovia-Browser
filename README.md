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

![Fenovia new tab, native](docs/native-newtab.png)

## Engine

Fenovia renders with **[Servo](https://github.com/servo/servo)**, the
independent, Rust-native web engine — not Chromium, not WebKit. The engine
runs as a separate process across a typed boundary: the untrusted web stays
on the far side, and what crosses into the interface is the rendered page.
The Fenovia window itself is Servo showing the interface.

Pinned engine: **Servo v0.9.0** (x86_64 Linux), fetched and checksum-verified
by `scripts/fetch-servo.sh`. Servo is MPL-2.0; Fenovia's own code is MIT.

## Status — v0.4.0, a real browser, honest limits

Working today, on the build VM, all Rust:

- **Native shell** (`shell/`): Servo 0.9 embedded in-process, liquid-glass
  chrome in egui — tabs, address bar with search, back/forward/reload/home,
  bookmarks bar + star, menu, privacy shield, find in page, dark/light
- **Internal pages**: new tab (clock, search, shortcut dials), settings,
  history, bookmarks, downloads, about (`fenovia://…`)
- **Persistence**: bookmarks, history, theme in `~/.config/fenovia/state.json`
- Proven by synthetic input in the real window: address-bar typing
  navigates, tabs open/close/switch, page links click through

Not yet, and not claimed:

- Privacy shield switches are visual until they gate the engine
- Downloads page is a shell until download handling lands
- No Verdvia integration yet: Resident in-page, dial gating, provenance
  records, branching tabs — that is the system milestone
- Not packaged into the Verdvia flake/ISO yet

## Run it

```bash
sudo apt-get install build-essential libssl-dev libdbus-1-dev \
  libfontconfig1-dev libfreetype6-dev libglib2.0-dev \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  libgstreamer-plugins-bad1.0-dev libx11-dev libxkbcommon-dev \
  libwayland-dev libegl1-mesa-dev libgl1-mesa-dev libunwind-dev \
  libudev-dev autoconf2.13 yasm nasm
cd shell && cargo run            # new tab page
cargo run -- servo.org           # or any address
```

First build compiles the Servo engine from source (about 18 minutes on
the build VM). Requirements: Rust stable, a display.

| Shortcut | Action |
|---|---|
| Alt+T | New tab |
| Alt+W | Close tab |
| Alt+F | Find in page |
| Alt+L | Select address bar |
| Alt+←/→ | Back / forward |
| Ctrl+R | Reload |

## Layout

```
shell/                 native Rust shell embedding Servo (the browser)
ui/index.html          Phantom's interface design (source of the native chrome)
ui/logo.svg            the Fenovia mark
scripts/fetch-servo.sh pinned engine fetch + checksum verification
docs/ARCHITECTURE.md   the boundary and where this goes
docs/native-newtab.png native new tab page, captured from the window
docs/native.png        native window on example.org after address-bar navigation
screenshots/           interface design shots (new tab, settings, light, shield)
```

![New tab](screenshots/01-new-tab.png)
![Settings](screenshots/02-settings.png)
![Light theme with menu](screenshots/03-light-menu.png)
![Privacy shield](screenshots/04-shield.png)

## Roadmap

1. **Verdvia integration** — Resident in the page under the autonomy
   dial, provenance record per page, tabs as branches.
2. **Shield that gates** — tracker/cookie/HTTPS switches wired into the
   engine, downloads handled for real.
3. **Packaging** — Fenovia in the Verdvia flake and ISO, default browser
   of the system.
4. **Verdicts that compound** — provenance records accumulate into a
   per-source trust history the judge can actually use.
