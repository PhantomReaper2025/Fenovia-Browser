#!/usr/bin/env python3
"""Fenovia Browser 0.1.0 — the window-way out of Verdvia.

Fenovia is Verdvia's browser: one surface shared by the human and the
Resident (Verdvia's built-in AI). Pages are rendered by the Servo engine
(https://github.com/servo/servo) running as a separate process — the same
typed-boundary pattern Verdvia uses everywhere: the untrusted web stays on
the far side of the boundary, and what crosses into the system is a
recorded page with its provenance attached.

v0.1 scope (honest): navigation by address bar, back/forward history,
scrolling, a provenance record for every page, and the Resident panel.
In-page link clicking and form interaction land when the shell embeds
Servo natively instead of driving the engine process.
"""

import argparse
import os
import subprocess
import sys
import tempfile
import threading
import time
import tkinter as tk
from datetime import datetime
from pathlib import Path
from urllib.parse import quote_plus, urlparse

from PIL import Image, ImageTk

VERSION = "0.1.0"
ENGINE = "Servo 0.9.0"
ROOT = Path(__file__).resolve().parent
HOME_PAGE = (ROOT / "startpage" / "home.html").as_uri()

# Verdvia HUD palette
BG = "#0b0f14"
PANEL = "#11161d"
PANEL_EDGE = "#1f2933"
TEXT = "#e6edf3"
MUTED = "#8b98a5"
FAINT = "#5b6a77"
ACCENT = "#3ddc97"
AMBER = "#e8b44a"
FONT = "DejaVu Sans"
MONO = "DejaVu Sans Mono"

PAGE_W = 1080          # Servo render width (logical px)
PAGE_H = 2400          # Servo render height; the shell scrolls over it


def find_servoshell() -> Path | None:
    """Locate the Servo engine binary: env, vendored copy, then PATH."""
    env = os.environ.get("FENOVIA_SERVO")
    candidates = [Path(env)] if env else []
    candidates.append(ROOT / "vendor" / "servo" / "servoshell")
    for candidate in candidates:
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate
    for directory in os.environ.get("PATH", "").split(":"):
        candidate = Path(directory) / "servoshell"
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate
    return None


def normalize_address(text: str) -> str:
    """Turn address-bar text into a URL (bare words become a search)."""
    text = text.strip()
    if not text:
        return HOME_PAGE
    if text in ("fenovia://home", "about:home"):
        return HOME_PAGE
    if "://" in text or text.startswith("file:"):
        return text
    if "." in text and " " not in text:
        return "https://" + text
    return "https://html.duckduckgo.com/html/?q=" + quote_plus(text)


class ServoEngine:
    """Drives the Servo engine process across the boundary."""

    def __init__(self, binary: Path):
        self.binary = binary

    def render(self, url: str) -> tuple[Path, float]:
        """Render a URL to a PNG. Returns (image path, seconds)."""
        out = Path(tempfile.mkstemp(suffix=".png", prefix="fenovia-")[1])
        start = time.monotonic()
        subprocess.run(
            [str(self.binary), "--headless", "-x",
             f"--window-size={PAGE_W}x{PAGE_H}", "-o", str(out), url],
            check=True, capture_output=True, timeout=60,
        )
        return out, time.monotonic() - start


class Fenovia(tk.Tk):
    def __init__(self, engine: ServoEngine, start_url: str):
        super().__init__()
        self.engine = engine
        self.title("Fenovia")
        self.geometry("1440x900")
        self.configure(bg=BG)
        self.history: list[str] = []
        self.history_index = -1
        self.current_url = ""
        self._photo = None
        self._build_ui()
        self.navigate(start_url)

    # ---------- UI construction ----------
    def _label(self, parent, text, size=10, color=TEXT, bold=False,
               mono=False, **kw):
        return tk.Label(parent, text=text, bg=kw.pop("bg", BG), fg=color,
                        font=(MONO if mono else FONT, size,
                              "bold" if bold else "normal"), **kw)

    def _button(self, parent, text, command, size=11):
        return tk.Button(parent, text=text, command=command, bg=PANEL,
                         fg=TEXT, activebackground=PANEL_EDGE,
                         activeforeground=TEXT, relief="flat", bd=0,
                         font=(FONT, size), padx=10, pady=4,
                         highlightthickness=0, cursor="hand2")

    def _build_ui(self):
        # Header: wordmark, branch chips, dial + Resident state
        header = tk.Frame(self, bg=BG, height=54)
        header.pack(fill="x", padx=16, pady=(12, 4))
        self._label(header, "◈ FENOVIA", 15, TEXT, bold=True).pack(side="left")
        self._label(header, "  browser of Verdvia", 10, FAINT).pack(side="left", pady=(4, 0))
        chip = tk.Frame(header, bg=PANEL, highlightbackground=PANEL_EDGE,
                        highlightthickness=1)
        chip.pack(side="left", padx=(28, 0))
        self._label(chip, " ● work/main ", 10, ACCENT, bg=PANEL).pack()
        self._button(header, "+ fork branch", lambda: None, 10).pack(side="left", padx=8)
        self._label(header, "RESIDENT  IDLE", 10, MUTED, mono=True).pack(side="right", padx=(16, 0))
        dial = tk.Frame(header, bg=PANEL, highlightbackground=AMBER,
                        highlightthickness=1)
        dial.pack(side="right")
        self._label(dial, " DIAL · SHADOW ", 10, AMBER, bg=PANEL, mono=True).pack()

        # Toolbar: navigation + address + provenance pill
        bar = tk.Frame(self, bg=BG)
        bar.pack(fill="x", padx=16, pady=6)
        self._button(bar, "←", self.back).pack(side="left")
        self._button(bar, "→", self.forward).pack(side="left", padx=4)
        self._button(bar, "⟳", lambda: self.navigate(self.current_url, push=False)).pack(side="left")
        self._button(bar, "⌂", lambda: self.navigate(HOME_PAGE)).pack(side="left", padx=4)
        self.address = tk.Entry(bar, bg=PANEL, fg=TEXT, insertbackground=TEXT,
                                relief="flat", font=(MONO, 11),
                                highlightbackground=PANEL_EDGE,
                                highlightcolor=ACCENT, highlightthickness=1)
        self.address.pack(side="left", fill="x", expand=True, padx=8, ipady=6)
        self.address.bind("<Return>", lambda _e: self.navigate(self.address.get()))
        self.pill = self._label(bar, " source recorded ", 9, ACCENT,
                                bg=PANEL, mono=True)
        self.pill.pack(side="left")
        self._button(bar, "Go", lambda: self.navigate(self.address.get())).pack(side="left", padx=(8, 0))

        # Body: page surface + Resident panel
        body = tk.Frame(self, bg=BG)
        body.pack(fill="both", expand=True, padx=16, pady=4)
        page_frame = tk.Frame(body, bg=BG,
                              highlightbackground=PANEL_EDGE, highlightthickness=1)
        page_frame.pack(side="left", fill="both", expand=True)
        self.canvas = tk.Canvas(page_frame, bg=BG, highlightthickness=0)
        self.canvas.pack(side="left", fill="both", expand=True)
        scroll = tk.Scrollbar(page_frame, orient="vertical",
                              command=self.canvas.yview, bg=PANEL,
                              troughcolor=BG, relief="flat", bd=0)
        scroll.pack(side="right", fill="y")
        self.canvas.configure(yscrollcommand=scroll.set)
        self.canvas.bind_all("<MouseWheel>",
                             lambda e: self.canvas.yview_scroll(-e.delta // 40, "units"))
        self.canvas.bind_all("<Button-4>",
                             lambda _e: self.canvas.yview_scroll(-3, "units"))
        self.canvas.bind_all("<Button-5>",
                             lambda _e: self.canvas.yview_scroll(3, "units"))
        self._build_panel(body)

        # Footer status line
        self.status = self._label(self, "", 9, FAINT, mono=True)
        self.status.pack(fill="x", padx=16, pady=(2, 10))

    def _build_panel(self, body):
        panel = tk.Frame(body, bg=PANEL, width=300,
                         highlightbackground=PANEL_EDGE, highlightthickness=1)
        panel.pack(side="right", fill="y", padx=(12, 0))
        panel.pack_propagate(False)
        inner = tk.Frame(panel, bg=PANEL)
        inner.pack(fill="both", expand=True, padx=16, pady=14)

        self._label(inner, "RESIDENT", 10, ACCENT, bold=True, bg=PANEL).pack(anchor="w")
        self._label(inner, "Watching this branch. Nothing acts\nwithout passing the dial.",
                    10, MUTED, bg=PANEL, justify="left").pack(anchor="w", pady=(4, 14))

        self._label(inner, "PROVENANCE RECORD", 9, FAINT, bg=PANEL, mono=True).pack(anchor="w")
        self.record = {}
        for key in ("source", "scheme", "fetched", "engine", "render"):
            row = tk.Frame(inner, bg=PANEL)
            row.pack(fill="x", pady=2)
            self._label(row, key, 9, FAINT, bg=PANEL, mono=True, width=8,
                        anchor="w").pack(side="left")
            value = self._label(row, "—", 9, TEXT, bg=PANEL, mono=True, anchor="w")
            value.pack(side="left")
            self.record[key] = value

        verdict = tk.Frame(inner, bg=BG, highlightbackground=AMBER,
                           highlightthickness=1)
        verdict.pack(fill="x", pady=(14, 14))
        self._label(verdict, "VERDICT · UNJUDGED", 10, AMBER, bg=BG,
                    mono=True).pack(pady=6)

        self._label(inner, "GATED ACTIONS", 9, FAINT, bg=PANEL, mono=True).pack(anchor="w")
        for action in ("submit form", "post / publish", "buy / pay", "sign in"):
            row = tk.Frame(inner, bg=PANEL)
            row.pack(fill="x", pady=2)
            self._label(row, "⦸", 10, AMBER, bg=PANEL).pack(side="left")
            self._label(row, f"  {action}", 10, MUTED, bg=PANEL).pack(side="left")
            self._label(row, "judge first", 9, FAINT, bg=PANEL,
                        mono=True).pack(side="right")

        self._label(inner, "FORK · JUDGE · PROMOTE", 9, FAINT, bg=PANEL,
                    mono=True).pack(anchor="w", pady=(18, 0))

    # ---------- navigation ----------
    def navigate(self, text: str, push: bool = True):
        url = normalize_address(text)
        if push:
            self.history = self.history[: self.history_index + 1] + [url]
            self.history_index += 1
        self.current_url = url
        self.address.delete(0, "end")
        self.address.insert(0, url if url != HOME_PAGE else "fenovia://home")
        self.status.configure(text=f"rendering {url} …")
        threading.Thread(target=self._render, args=(url,), daemon=True).start()

    def _render(self, url: str):
        try:
            image_path, seconds = self.engine.render(url)
        except Exception as exc:  # engine failure is shown, never hidden
            self.after(0, self.status.configure,
                       {"text": f"engine error: {exc}"})
            return
        self.after(0, self._show, url, image_path, seconds)

    def _show(self, url: str, image_path: Path, seconds: float):
        image = Image.open(image_path)
        self._photo = ImageTk.PhotoImage(image)
        self.canvas.delete("all")
        self.canvas.create_image(0, 0, anchor="nw", image=self._photo)
        self.canvas.configure(scrollregion=(0, 0, image.width, image.height))
        self.canvas.yview_moveto(0)

        parsed = urlparse(url)
        source = parsed.netloc or "local start page"
        self.record["source"].configure(text=source)
        self.record["scheme"].configure(text=parsed.scheme or "file")
        self.record["fetched"].configure(
            text=datetime.now().strftime("%H:%M:%S"))
        self.record["engine"].configure(text=ENGINE)
        self.record["render"].configure(text=f"{seconds:.1f}s")
        self.pill.configure(
            text=" https · source recorded " if parsed.scheme == "https"
            else " local · source recorded ")
        self.status.configure(
            text=f"{ENGINE} · rendered in {seconds:.1f}s · branch work/main"
                 f" · Fenovia {VERSION}")

    def back(self):
        if self.history_index > 0:
            self.history_index -= 1
            self.navigate(self.history[self.history_index], push=False)

    def forward(self):
        if self.history_index < len(self.history) - 1:
            self.history_index += 1
            self.navigate(self.history[self.history_index], push=False)


def main() -> int:
    parser = argparse.ArgumentParser(description="Fenovia Browser")
    parser.add_argument("url", nargs="?", default="fenovia://home",
                        help="page to open (default: Fenovia home)")
    args = parser.parse_args()

    binary = find_servoshell()
    if binary is None:
        print("Servo engine not found. Run scripts/fetch-servo.sh first, "
              "or set FENOVIA_SERVO=/path/to/servoshell", file=sys.stderr)
        return 1
    Fenovia(ServoEngine(binary), normalize_address(args.url)).mainloop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
