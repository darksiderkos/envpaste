# envpaste

A one-time web form for secrets that coding agents ask for. Read **DESIGN.md** first: it holds the
agreed design, the wire format, the threat model and the milestones.

## Build and test

No local Rust needed: `scripts/cargo.sh` runs cargo in a container as your user (it builds the
`envpaste-dev` image on first use; caches live in `target/`).

- `scripts/cargo.sh test --workspace --all-features` (`--all-features` turns on the protocol's `crypto`
  feature, which the interop test needs)
- `scripts/cargo.sh clippy --workspace --all-targets --all-features -- -D warnings`
- `node --test tests/web/*.test.mjs`: page crypto and .env parser (Node 22+)
- `node tests/interop/gen-vectors.mjs` regenerates `tests/interop/vectors.json` after a crypto change
- `scripts/e2e.sh`: headless Chromium against the real server image; screenshots in `target/e2e/`
- `tests/setup/run.sh envpaste:e2e`: runs `setup.sh` in a throwaway HOME (first run, re-run, port change);
  needs `target/release/envpaste`, which `scripts/e2e.sh` builds
- `scripts/cargo.sh fmt --all`
- `docker build -t envpaste:dev .` builds the server image (`docker buildx build --platform
  linux/amd64,linux/arm64 .` for both architectures).
- CI (`.github/workflows/ci.yml`) runs all of the above plus the image size check on every push.
- Release: bump `version` in the root `Cargo.toml`, commit, push a tag `vX.Y.Z` (or `vX.Y.Z-rc.N` for
  a prerelease). `release.yml` pushes `ghcr.io/darksiderkos/envpaste` and attaches the CLI binaries
  and `SHA256SUMS`, the names `install.sh` downloads.

## Rules

- Server image budget: 1.5 MB. Check the size after adding any server dependency. Keep TLS, HTTP
  clients, regex engines, logging frameworks and argument parsers out of the server.
- The server never sees plaintext values, never writes to disk and never makes outbound connections.
- Never log tokens, fill links or payloads.
- The page (`web/`) is plain HTML, CSS and ES modules: no framework, no build step, no third-party
  code, no inline scripts or styles (the CSP forbids them). Build DOM with `textContent`, never
  `innerHTML`: titles and hints come from agents.
- The CLI prints secret values only for `pull --stdout`. Errors and output name keys, never values.
- A wire-format change goes into `crates/protocol` and DESIGN.md in the same change. A CLI change
  updates `envpaste help`, README.md and, when agents use it differently, `skills/envpaste/SKILL.md`.
- Repo: `github.com/darksiderkos/envpaste`, remote `origin`. Kos allowed pushing to it (2026-12-14).
  Public since 2026-12-14: everything pushed is published.
