# envpaste: design (v0.1)

Status: agreed 2026-12-14. License MIT. Repo `github.com/darksiderkos/envpaste`, image `ghcr.io/darksiderkos/envpaste`.

## Problem

A coding agent (Claude Code, Codex, ...) building a service needs secrets: an API key, a bot token, a
webhook secret. Today the human pastes them into the chat (they end up in transcripts and model
context) or edits `.env` files and deploy settings by hand.

## What envpaste is

A one-time web form for secrets that an agent asks for.

1. The agent runs `envpaste request STRIPE_SECRET_KEY STRIPE_WEBHOOK_SECRET`.
2. The human gets a link, opens it on a phone or desktop, fills in the values, presses Submit.
3. The values are encrypted in the browser. The server only holds ciphertext, in memory.
4. The agent runs `envpaste pull <id> --out .env` and decrypts locally, straight into the file.
   The values never pass through the chat or the model's context.

The server knows nothing about where the values go. It is a small relay: no filesystem, no database,
no outbound connections. The agent decides the destination (`--out .env`, or a pipe into
`docker secret create`, a deploy tool's API, ...).

## Non-goals (v0.1)

- Not a vault: nothing is stored after the TTL, no `run --` injection, no rotation.
- No delivery targets in the server (`.env` writing, Komodo, GitHub, ...): that is the agent's job.
- No proxy that adds keys to the agent's own API calls (OneCLI, Infisical Agent Vault do that).
- No MCP server: an MCP tool result lands in the model's context, so pickup can't be an MCP tool.
  The CLI plus a skill covers every agent that has a shell.
- No users, teams or accounts. No TLS inside the server.

## Components

| Part | What | Tech |
|---|---|---|
| `envpaste-server` | API + fill page, in-memory store | Rust, axum, tokio (current-thread runtime) |
| fill page | One form, encrypts in the browser | Plain HTML + JS + CSS, WebCrypto, no framework, no build step, embedded in the binary |
| `envpaste` CLI | `request`, `wait`, `status`, `pull`, `cancel`, `gen` | Rust, RustCrypto crates, blocking HTTP client |
| skill | Tells agents how and when to use the CLI | `skills/envpaste/SKILL.md` |

## Flow

```
agent (CLI)                         server (memory)                     human (browser)
-----------                         ---------------                     ---------------
make X25519 keypair, keep private
POST /api/requests  ─────────────▶  store request + public key
                    ◀─────────────  id, fill link, pickup token
print link + check code  ─ (chat, optional webhook push) ─────────────▶ open link
                                    GET /api/fill/{t}  ◀──────────────  load form (names, hints, public key)
GET /api/requests/{id}?wait=60 ──▶  (holds until filled or timeout)     fill, Submit
                                    POST /api/fill/{t} ◀──────────────  encrypt in browser, send ciphertext
                    ◀─────────────  state: filled, names: [...]
GET /api/requests/{id}/payload ──▶  reads += 1 (wiped at max_reads)
decrypt locally → --out .env / --stdout pipe
```

## Server

### In-memory request

| Field | Notes |
|---|---|
| `id` | 128-bit random, base64url. Not secret on its own. |
| `fill_token` | 128-bit random, only in the fill link. Server keeps its SHA-256. |
| `pickup_token` | 256-bit random, returned once to the CLI. Server keeps its SHA-256. |
| `title`, `requester` | Title from the agent; requester = label of the agent token used. |
| `keys[]` | `name`, `hint?`, `pattern?`, `optional?` |
| `public_key` | X25519, 32 bytes, from the CLI |
| `expires_at` | TTL default 4 h, max 24 h |
| `max_reads`, `reads` | Default 3, max 10 |
| `state` | `pending` → `filled`. Expired, cancelled and fully read requests are wiped and answer `404`. |
| `payload` | `{ephemeral_public_key, nonce, ciphertext}` once filled, max 64 KiB |
| `filled` | Names the human filled (names are not secret) |

A sweeper task removes expired requests every 30 s. A restart drops everything; requests are
short-lived, so that is acceptable. One instance only.

### API

Agent routes need `Authorization: Bearer <agent token>`. Per-request routes need the pickup token.

| Route | Auth | Does |
|---|---|---|
| `POST /api/requests` | agent token | Create. Body: `title`, `keys[]`, `public_key`, `ttl_seconds?`, `max_reads?`. Returns `id`, `fill_url`, `pickup_token`, `expires_at`. |
| `GET /api/requests/{id}?wait=N` | pickup token | State + filled names. With `wait` (max 120 s) holds the response until the state changes. |
| `GET /api/requests/{id}/payload` | pickup token | Encrypted payload. Counts a read; the request is wiped at `max_reads`. |
| `DELETE /api/requests/{id}` | pickup token | Cancel and wipe. |
| `GET /f/{fill_token}` | link | The fill page. |
| `GET /api/fill/{fill_token}` | link | Title, requester, keys, public key, expiry. No values. |
| `POST /api/fill/{fill_token}` | link | Ciphertext + filled names. Once only; later calls get `410 Gone`. |
| `GET /healthz` | none | `ok`. The binary also takes `--healthcheck` (scratch image has no curl). |

Validation: key names `^[A-Za-z_][A-Za-z0-9_]*$`, at most 50 keys, hint ≤ 500 chars, pattern ≤ 200
chars, title ≤ 200 chars. The server does not run `pattern`; only the page does (keeps the regex
engine out of the binary).

### Config (env vars)

| Var | Default |
|---|---|
| `ENVPASTE_AGENT_TOKENS` | required: `label:token[,label:token...]` (label shows on the page as the requester) |
| `ENVPASTE_PUBLIC_URL` | required: base URL used in fill links |
| `ENVPASTE_LISTEN` | `0.0.0.0:8080` |
| `ENVPASTE_DEFAULT_TTL` / `ENVPASTE_MAX_TTL` | `4h` / `24h`, the default never above the maximum |
| `ENVPASTE_DEFAULT_READS` / `ENVPASTE_MAX_READS` | `3` / `10` |
| `ENVPASTE_MAX_OPEN` | `100` open requests |

### HTTP hardening

- CSP: `default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; form-action 'none'; frame-ancestors 'none'; base-uri 'none'`.
- `Referrer-Policy: no-referrer` (the fill token is in the URL), `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`.
- Body limit 64 KiB. Token checks in constant time. Logs never contain tokens or payloads (`/f/<redacted>`).

## Encryption

- Per request, the CLI makes an X25519 keypair. The private key never leaves the agent's machine.
- The page makes an ephemeral X25519 keypair, derives the shared secret with WebCrypto `deriveBits`
  (explicit length 256), then `HKDF-SHA256(salt = ephemeral_pub || request_pub, info = "envpaste/v1" || id)`
  → 32-byte key → `AES-256-GCM`, random 96-bit nonce, AAD = `"envpaste/v1" || id`.
- Plaintext is JSON `{"NAME": "value", ...}`.
- Browser support: WebCrypto X25519 in Chrome 133+, Firefox 130+, Safari 17+. WebCrypto works only
  in a secure context, so the page must be served over HTTPS (or localhost).
- **Check code:** the CLI prints a short fingerprint of its public key (e.g. `4F9A-21C7`); the page shows
  the fingerprint of the key it got. If they differ, the server swapped the key.

## CLI

```
envpaste request NAME[?][:hint] ... [--title T] [--ttl 4h] [--reads 3] [--pattern NAME=REGEX]
                 [--notify URL] [--notify-format text|ntfy|json] [--no-notify] [--json]
envpaste wait <id> [--timeout 10m] [--json]
envpaste status <id> [--json]
envpaste pull <id> (--out FILE | --stdout [--format env|export|json|raw] [--key NAME])
envpaste cancel <id>
envpaste gen NAME ... --out FILE [--length 32] [--charset alnum|hex|base64url] [--force]
```

- `NAME?` marks an optional key; `--pattern NAME=REGEX` adds a format check shown on the page.
- `request` prints the link, the check code, the id and the expiry. Nothing secret. It refuses a
  server whose answer carries a different check code, and warns about plain HTTP off localhost.
- The private key and pickup token go to the state dir, `<id>.json` (dir 0700, file 0600), so the
  agent only ever handles the `id`. Records are removed an hour after expiry, and by `cancel`.
- `wait` long-polls `?wait=60` until the timeout. Exit codes: `0` filled, `2` expired or
  cancelled, `3` timeout, `1` other errors, `64` usage errors.
- `pull` needs `--out` or `--stdout` explicitly, so values are never printed by accident.
  `--out` merges into a dotenv file: replaces the first `NAME=` line, drops later duplicates,
  appends new names, keeps comments and CRLF, writes atomically through symlinks; a new file gets
  mode 0600, an existing one keeps its mode. Only requested names are written, in request order.
- `gen` writes random values for internal secrets (DB password, JWT secret) without asking the
  human and without printing them; it refuses names already in the file unless `--force`.
- `--notify URL` (or `ENVPASTE_NOTIFY`): the CLI POSTs the link to a webhook. `text` is a plain
  sentence; `ntfy` adds `Title`, `Click` and `Tags` headers; `json` sends
  `{title, url, check_code, expires_at, keys}`. A failed webhook is a warning, not an error.
- Settings: `ENVPASTE_URL`, `ENVPASTE_TOKEN`, `ENVPASTE_NOTIFY`, `ENVPASTE_NOTIFY_FORMAT`,
  `ENVPASTE_STATE_DIR`, from the environment first, then `KEY=value` lines in the config file:
  `$ENVPASTE_CONFIG`, else `$XDG_CONFIG_HOME/envpaste/env`, `%APPDATA%\envpaste\env`,
  `~/.config/envpaste/env`. State dir: `$ENVPASTE_STATE_DIR`, else `$XDG_STATE_HOME/envpaste`,
  `%LOCALAPPDATA%\envpaste`, `~/.local/state/envpaste`.

## Fill page

- Shows title, requester, check code and an expiry countdown.
- One field per key: name, hint, masked input with a show toggle, "optional" marker, a non-blocking
  warning when the value doesn't match `pattern`.
- "Paste a .env block": parses `KEY=value` lines (quotes, `export`, comments) and fills matching fields.
- Submit encrypts, sends, clears the inputs and shows "Sent. You can close this page."
- Works on phones. Light and dark via `prefers-color-scheme`. No storage, no third-party assets.
  Budget: 30 KB for all assets.

## Skill (`skills/envpaste/SKILL.md`)

One skill for Claude Code (`~/.claude/skills/`) and Codex (`~/.agents/skills/`). It sorts each
value into internal (`gen`) or external (`request`), hands the human the link and check code,
waits, delivers with `pull --out` or a `--stdout` pipe, and keeps every secret a name in the
agent's context. The file itself is the source of truth for its rules.

## Threat model

Protects against:
- Secret values in chats, model context and transcripts, when the agent follows the skill.
- A server leak: the server only ever holds ciphertext, in memory, for minutes.
- A leaked fill link: it can be submitted once, and reading needs the pickup token plus the private key.

Does not protect against:
- An agent with a shell reading the destination file later (`cat .env`).
- A malicious server operator serving modified page JS (a limit of every web-based E2E tool;
  self-host it, or trust the host).
- A compromised browser or agent machine.

## Repo layout

```
Cargo.toml              workspace
crates/protocol/        shared request/response types, check-code format; `crypto` feature (CLI only)
crates/server/          envpaste-server
crates/cli/             envpaste
web/                    index.html, app.js, crypto.js, dotenv.js, app.css (embedded into the server)
skills/envpaste/        SKILL.md
docs/                   README images
install.sh              CLI installer from GitHub releases (checks SHA256SUMS)
setup.sh                one-step local setup: server in Docker, CLI, settings, skill; re-run updates
deploy/                 compose examples: Traefik, Caddy, Tailscale
tests/web/              node:test unit tests for crypto.js and dotenv.js
tests/interop/          vectors made by web/crypto.js that the Rust side must decrypt
tests/e2e/              headless Chromium fills a real request against the server image (scripts/e2e.sh)
tests/setup/            setup.sh in a throwaway HOME
Dockerfile              FROM scratch, static musl, non-root, read-only rootfs
.github/workflows/      ci (fmt, clippy, tests, image size check), release (GHCR multi-arch, CLI binaries)
```

## Size budget

- Server image ≤ 1.5 MB; CI fails above it. Measured 2026-12-14 after milestone 2 (page embedded):
  0.996 MB image, 0.51 MB gzip download, about 0.5 MB idle RAM (axum, `opt-level="z"`, LTO,
  `panic="abort"`, stripped). A Go prototype of the milestone-1 server was 6.45 MB / 2.78 MB / 1.9 MB.
- Page assets ≤ 30 KB (a server test enforces it). Measured: 19.8 KB.
- The image is multi-arch without emulation: the build stage runs on the build platform and
  cross-compiles; the server has no C dependencies, so `rust-lld` links the arm64 binary (0.87 MB).
- CLI: about 2 MB static. TLS is rustls with the ring provider (rustls flags ring for lacking
  post-quantum key exchange; TLS here only carries short-lived tokens and already-encrypted
  payloads). Linux binaries are built with `cargo zigbuild` for musl, so ring's C cross-compiles.
- Keep out of the server: TLS, HTTP client, regex engine, logging frameworks, CLI-arg parsers.

## Milestones

1. Protocol crate + server with the in-memory store and API, with tests. **Done 2026-12-14.**
2. Fill page + WebCrypto + interop test. **Done 2026-12-14.**
3. CLI: `request`, `wait`, `status`, `pull`, `cancel`, `gen`, `--notify`. **Done 2026-12-14.**
4. Dockerfile, deploy examples, skill, README. **Done 2026-12-14.**
5. CI + release workflow (GHCR multi-arch, CLI binaries for Linux and macOS on x86_64 and arm64, Windows x86_64). **Done 2026-12-14**: CI green, `v0.1.0-rc.1` released through the whole pipeline.
6. Dogfood on kos-ubuntu at `https://envpaste.lan.kostalabs.top` (Traefik labels, LAN only). **Done 2026-12-14**: CLI and skill installed for Claude Code and Codex; a headless Claude Code agent filled a `.env` through it without seeing a value.
