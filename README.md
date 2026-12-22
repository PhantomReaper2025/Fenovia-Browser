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
independent, Rust-native web engine — not Chromium, not WebKit. Servo 0.9
runs **in-process** in the Rust shell (the crates.io `servo` crate): pages
paint offscreen by the engine, and the native egui chrome frames them in
the same window. Servo is MPL-2.0; Fenovia's own code is MIT.

## Status — Phantom's design, ported pixel-for-pixel

Working today, on the build VM, all Rust:

- **Interface**: Phantom's `ui/index.html` design ported value-for-value
  to native egui — his WebGL liquid shader, embedded Outfit, sliding
  blob tabs, exact dark/light tokens, floating menu/shield/find pops,
  <700px responsive rules. The screenshots below are the running native UI.
- **Browser**: tabs, address bar with search,
  back/forward/reload/home, bookmarks bar + star, menu, find in page,
  zoom, loading sweep, session restore, dark/light
- **Shield that gates**: tracker requests blocked at the network layer
  and counted, page cookie writes blocked, HTTP→HTTPS upgrade
- **Downloads**: real fetches to ~/Downloads with records
- **Internal pages**: new tab, settings, history, bookmarks, downloads,
  about
- **Persistence**: everything in `~/.config/fenovia/state.json`
- **Packaging**: `flake.nix` for Verdvia/NixOS, desktop entry, icon,
  `packaging/install.sh`

Not yet, and not claimed:

- The Verdvia ISO (Build 039) still has to include the flake package —
  that lands in the Verdvia repo, not here
- Servo is a young engine: some sites will break in ways Chrome would not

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
shell/src/main.rs      Servo embedding, window/input, chrome + internal pages
shell/src/theme.rs     design tokens, Outfit loading, painting helpers
shell/src/icons.rs     chrome icons traced from ui/index.html's SVGs
shell/src/liquid.rs    the liquid background (glow port of the WebGL shader)
shell/assets/          Outfit 400/500/600/700, embedded at build time
ui/index.html          Phantom's interface design (the spec the chrome implements)
ui/logo.svg            the Fenovia mark
scripts/fetch-servo.sh legacy pinned Servo binary fetch (pre-native shell)
packaging/fenovia.png  app icon rendered from ui/logo.svg (512x512, transparent)
docs/ARCHITECTURE.md   the boundary and where this goes
docs/native-*.png      Fenovia running: new tab, settings, light+menu, shield
screenshots/           Phantom's design reference frames, matched against above
```

Captured from the running native UI at 1280×800 (liquid field frozen
for the capture); `screenshots/` holds the original design frames they
were matched against.

![New tab, native](docs/native-newtab.png)
![Settings, native](docs/native-settings.png)
![Light theme with menu, native](docs/native-light-menu.png)
![Privacy shield, native](docs/native-shield.png)

## Roadmap

1. **In the ISO** — Fenovia as Verdvia's default browser via the flake.
2. **Verdicts that compound** — provenance records accumulate into a
   per-source trust history the judge can actually use.
