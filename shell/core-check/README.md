# Core checks (no Servo build required)

This small crate imports the real browser's URL normalization, request-filter
parser/matcher, history suggestion ranking, atomic storage, error-page model,
and profile locking. It does not duplicate their implementation or pretend
to test the graphical browser.

Run from the repository root with Rust 1.101.0:

    cargo +1.101.0 test --manifest-path shell/core-check/Cargo.toml --locked

The independent lockfile pins the direct dependencies to the application
lockfile's versions. When those upgrade, update this manifest and lockfile
in the same change. Full release build, download integration and graphical
smoke tests remain separate gates (scripts/ci.sh and scripts/smoke-xvfb.sh).
