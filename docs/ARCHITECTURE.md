# Fenovia architecture

## One surface, two users

Verdvia has two first-class users — the human and the Resident — sharing
one typed system state. A conventional browser breaks that: it is a human
surface that an AI can only poke from outside, through screenshots and
synthetic clicks. Fenovia exists to close that gap. The browser is a
Verdvia surface first and a web renderer second.

## The boundary

The web is untrusted input. Fenovia therefore keeps the rendering engine —
Servo — on the far side of a process boundary:

```
┌──────────────────────────── Verdvia ────────────────────────────┐
│  Human ──┐                                                      │
│          ├── Fenovia shell ── provenance record ── judge/dial   │
│  Resident┘        │                                             │
│                   │  typed request: render(url)                 │
│  ─────────────────┼───────────────────────────────────────────  │
│                   ▼                                             │
│             Servo engine process  ──►  the untrusted web        │
└─────────────────────────────────────────────────────────────────┘
```

What crosses back is never raw web content trusted as-is. It is a rendered
page **plus its record**: source, scheme, fetch time, engine, render time,
and a verdict that starts at `UNJUDGED`. The Resident reads the record
alongside the page, the same way it reads every other typed object in
Verdvia.

In v0.2 the interface is the liquid-glass UI in `ui/index.html`, served by
`fenovia.py`, which renders each navigation through the Servo binary
(`servoshell --headless`, cached) and shows the rendered surface in the
interface. The Fenovia window is Servo itself displaying that interface.
The roadmap replaces the render transport with native Servo embedding in
one Rust binary — the boundary stays, the transport gets interactive
(links, forms, live DOM access for the Resident through typed interfaces,
never synthetic mouse control).

## Branches, not tabs

A tab strip forgets how you got anywhere. Fenovia treats a line of
browsing as a Verdvia branch: forkable, comparable, disposable. Research
that goes nowhere is discarded with its branch; a line that proves out is
promoted into the record. The branch chip in the header is that state,
named the Verdvia way (`work/main`).

## The dial

Outbound actions — submit, post, buy, sign in — are the browser equivalent
of a system changelist. They are formed as typed actions, judged, and
executed only as far as the autonomy dial allows:

- **Off** — the Resident watches and records; it does not act.
- **Shadow** — actions are formed and judged, shown, not executed.
- **Live** — judged actions execute, with rollback where the web allows it.

## Why Servo

- Independent engine: no Chromium monoculture inside an OS whose whole
  point is owning its stack.
- Rust-native, matching Verdvia's Rust-for-everything rule.
- Embeddable by design (`libservo`), which is where the roadmap goes.
- MPL-2.0, compatible with shipping inside Verdvia.
