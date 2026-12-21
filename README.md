# Fenovia Browser

**The window-way out of Verdvia.**

Fenovia is the browser of [Verdvia](https://github.com/PhantomReaper2025/Verdvia),
the AI-native operating system built for two first-class users: the human at
the desktop, and the Resident — Verdvia's built-in AI — operating the same
system natively. Fenovia is where both of them meet the web: **one surface,
shared**, instead of the AI scraping screenshots from outside a browser it
does not own.

The name: *fenestra* (window) + *via* (way). Verdvia is the system.
Fenovia is its window.

![Fenovia 0.1.0](docs/screenshot.png)

## The law

Everything in Verdvia runs **fork · judge · promote**, and browsing is no
exception:

- **Fork** — tabs are branches. Every line of browsing can fork, be
  compared, and roll back. History is a tree, not a pile.
- **Judge** — every page arrives with a provenance record: where it came
  from, when it was fetched, what rendered it. A page is recorded before
  it is believed, and its verdict starts at `UNJUDGED`.
- **Promote** — outbound actions (submit, post, buy, sign in) pass the
  judge under the user's autonomy dial — off, shadow, or live — before
  they happen. Nothing leaves the machine unjudged.

## Engine

Fenovia renders with **[Servo](https://github.com/servo/servo)**, the
independent, Rust-native web engine — not Chromium, not WebKit. The engine
runs as a separate process across a typed boundary: the untrusted web stays
on the far side, and what crosses into Verdvia is a recorded page with its
provenance attached. That boundary is the architecture, not a shortcut.

Pinned engine: **Servo v0.9.0** (x86_64 Linux), fetched and checksum-verified
by `scripts/fetch-servo.sh`. Servo is MPL-2.0; Fenovia's own code is MIT.

## Status — v0.1.0, honest limits

Working today, on the build VM:

- Address-bar navigation (bare words become a search), back/forward history
- Servo-rendered pages with scrolling, plus the Fenovia start page
- A provenance record and verdict panel for every page
- The Resident panel: dial state, gated actions, branch identity

Not yet, and not claimed:

- In-page link clicking and form interaction — these land when the shell
  embeds Servo natively instead of driving the engine process
- Multiple live branches (the branch chip is real state; forking is next)
- The Resident acting inside pages under the dial

## Run it

```bash
./scripts/fetch-servo.sh          # pinned Servo engine, checksum-verified
sudo apt-get install libgstreamer1.0-0 \
  libgstreamer-plugins-base1.0-0 libgstreamer-plugins-bad1.0-0
python3 fenovia.py                # opens fenovia://home
python3 fenovia.py example.org    # or any address
```

Requirements: Python 3.10+, Tkinter, Pillow. Set `FENOVIA_SERVO` to use a
Servo binary from somewhere else.

## Layout

```
fenovia.py            the shell: UI, navigation, provenance, Resident panel
startpage/home.html   fenovia://home, rendered by Servo like any page
scripts/fetch-servo.sh  pinned engine fetch + checksum verification
docs/ARCHITECTURE.md  the boundary, the record, and where this goes
docs/screenshot.png   Fenovia 0.1.0 running on the build VM
```

## Roadmap

1. **Native Servo embedding** — in-page links, forms, live interaction;
   the shell and engine become one Rust binary.
2. **Branching tabs** — fork a line of browsing, compare branches,
   promote or discard, exactly like Verdvia state.
3. **Resident in the page** — the AI reads and acts through the typed
   surface under the dial; every action judged, every claim sourced.
4. **Verdicts that compound** — provenance records accumulate into a
   per-source trust history the judge can actually use.
