# Notices

Fenovia's own code is MIT (see LICENSE).

The Servo engine (https://github.com/servo/servo) is Mozilla Public
License 2.0. Fenovia depends on the `servo` crate; the engine binary
used by the 0.2 interface host is fetched at build time and is not part
of this repository.

Adapted from Servo v0.9.0 under MPL-2.0, with attribution in-file:

- `shell/src/main.rs` — window/event-loop structure from
  `components/servo/examples/winit_minimal.rs`.
- `shell/src/keyutils.rs` — keyboard conversion from
  `ports/servoshell/desktop/keyutils.rs`.
