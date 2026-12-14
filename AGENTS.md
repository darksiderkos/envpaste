# envpaste

A one-time web form for secrets that coding agents ask for. Read **DESIGN.md** first: it holds the
agreed design, the wire format, the threat model and the milestones.

## Build and test

No local Rust needed: `scripts/cargo.sh` runs cargo in a container as your user (it builds the
`envpaste-dev` image on first use; caches live in `target/`).

- `scripts/cargo.sh test --workspace`
- `scripts/cargo.sh clippy --workspace --all-targets -- -D warnings`
- `scripts/cargo.sh fmt --all`
- `docker build -t envpaste:dev .` builds the server image.

## Rules

- Server image budget: 1.5 MB. Check the size after adding any server dependency. Keep TLS, HTTP
  clients, regex engines, logging frameworks and argument parsers out of the server.
- The server never sees plaintext values, never writes to disk and never makes outbound connections.
- Never log tokens, fill links or payloads.
- A wire-format change goes into `crates/protocol` and DESIGN.md in the same change.
- Repo: `github.com/darksiderkos/envpaste`, remote `origin`. Kos allowed pushing to it (2026-12-14).
  It stays private until Kos says to make it public.
