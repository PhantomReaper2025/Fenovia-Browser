#!/usr/bin/env python3
"""Fenovia Browser 0.2.0 — the window-way out of Verdvia.

Fenovia is Verdvia's browser: one surface shared by the human and the
Resident (Verdvia's built-in AI). The interface (ui/index.html) is the
liquid-glass UI Phantom chose; pages are rendered by the Servo engine
(https://github.com/servo/servo) running as a separate process — the
untrusted web stays on the far side of the boundary, and what crosses
into the interface is the rendered page.

This program is the local host: it serves the interface, renders pages
through Servo on request (with a cache), and opens the Fenovia window
in Servo itself. Native Servo embedding — in-page links and forms —
is the next step; the boundary stays, the transport gets interactive.
"""

import argparse
import hashlib
import os
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

VERSION = "0.2.0"
ENGINE = "Servo 0.9.0"
ROOT = Path(__file__).resolve().parent
UI_DIR = ROOT / "ui"
CACHE_DIR = ROOT / ".cache" / "renders"
PAGE_W, PAGE_H = 1280, 2400


def find_servoshell() -> Path | None:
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


class Renderer:
    """Servo across the boundary: URL in, rendered page image out."""

    def __init__(self, binary: Path):
        self.binary = binary
        self.lock = threading.Lock()
        CACHE_DIR.mkdir(parents=True, exist_ok=True)

    def render(self, url: str) -> Path:
        key = hashlib.sha256(url.encode()).hexdigest()[:24]
        out = CACHE_DIR / f"{key}.png"
        if out.is_file() and out.stat().st_size > 0:
            return out
        with self.lock:
            if out.is_file() and out.stat().st_size > 0:
                return out
            subprocess.run(
                [str(self.binary), "--headless", "-x",
                 f"--window-size={PAGE_W}x{PAGE_H}", "-o", str(out), url],
                check=True, capture_output=True, timeout=90,
            )
        return out


def make_handler(renderer: Renderer):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def _send(self, code, body: bytes, content_type: str):
            self.send_response(code)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            parsed = urlparse(self.path)
            if parsed.path == "/api/render":
                url = parse_qs(parsed.query).get("url", [""])[0]
                if not url.startswith(("http://", "https://")):
                    return self._send(400, b"bad url", "text/plain")
                try:
                    image = renderer.render(url)
                except Exception as exc:
                    return self._send(502, f"engine error: {exc}".encode(),
                                      "text/plain")
                return self._send(200, image.read_bytes(), "image/png")
            name = "index.html" if parsed.path in ("/", "") \
                else parsed.path.lstrip("/")
            target = (UI_DIR / name).resolve()
            if UI_DIR.resolve() not in target.parents or not target.is_file():
                return self._send(404, b"not found", "text/plain")
            types = {".html": "text/html", ".svg": "image/svg+xml",
                     ".png": "image/png", ".css": "text/css",
                     ".js": "text/javascript"}
            self._send(200, target.read_bytes(),
                       types.get(target.suffix, "application/octet-stream"))

    return Handler


def main() -> int:
    parser = argparse.ArgumentParser(description="Fenovia Browser")
    parser.add_argument("--port", type=int, default=8377)
    parser.add_argument("--serve-only", action="store_true",
                        help="serve the interface without opening a window")
    args = parser.parse_args()

    binary = find_servoshell()
    if binary is None:
        print("Servo engine not found. Run scripts/fetch-servo.sh first, "
              "or set FENOVIA_SERVO=/path/to/servoshell", file=sys.stderr)
        return 1

    server = ThreadingHTTPServer(("127.0.0.1", args.port),
                                 make_handler(Renderer(binary)))
    url = f"http://127.0.0.1:{args.port}/"
    print(f"Fenovia {VERSION} · {ENGINE} · {url}")
    threading.Thread(target=server.serve_forever, daemon=True).start()

    if args.serve_only or not os.environ.get("DISPLAY"):
        print("Serving. Open the address above in a browser, or run with "
              "a display to get the Fenovia window.")
        try:
            threading.Event().wait()
        except KeyboardInterrupt:
            pass
        return 0

    # The Fenovia window is Servo itself, showing the interface.
    try:
        subprocess.run([str(binary), "--window-size=1280x800", url],
                       check=False)
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
