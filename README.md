# envpaste

A one-time web form for the secrets your coding agent needs. The agent names the keys, you fill
them in, and the values land in `.env` without passing through the chat.

<img src="docs/fill-page.png" alt="The envpaste fill page: a form with one masked field per requested key, a check code and an Encrypt and send button" width="480">

When Claude Code or Codex builds a service, sooner or later it needs a Stripe key, a bot token or a
database URL. Pasting the value into the chat puts it in the transcript and the model's context.
Opening `.env` yourself means switching windows and copying names by hand. With envpaste the agent
runs one command and gives you a link; you paste the values into a form; the agent writes them
where they belong and only ever sees the names.

- **Small.** The server is a 1 MB container with no database. Requests live in memory for minutes.
- **End-to-end encrypted.** Your browser encrypts to a key that never leaves the agent's machine.
  The server only holds ciphertext.
- **Agent-shaped.** One CLI and a skill for Claude Code and Codex. Nothing to wire into each
  project.

## How it works

```
agent: envpaste request STRIPE_SECRET_KEY DATABASE_URL
  → makes a key pair, keeps the private half, gets a one-time link from the server
you: open the link, compare the check code, paste the values, press "Encrypt and send"
  → your browser encrypts them (X25519, AES-256-GCM); the server stores ciphertext in memory
agent: envpaste wait <id> && envpaste pull <id> --out .env
  → decrypts on the agent's machine and merges the values into .env
```

The link works once. The server forgets the request after it is read a few times (3 by default) or
when it expires (30 minutes by default).

## Quick start

You need Docker (Linux or macOS). On the machine where your agent runs:

```sh
curl -fsSL https://raw.githubusercontent.com/darksiderkos/envpaste/main/setup.sh | sh
```

It starts the server in Docker at `http://localhost:17892`, installs the `envpaste` CLI to
`~/.local/bin`, connects the two with a new agent token in `~/.config/envpaste/env`, and installs
the skill for Claude Code and Codex. Run it again to update; the token stays the same. For
another port: `curl -fsSL .../setup.sh | ENVPASTE_PORT=17893 sh`.

Try it:

```console
$ envpaste request --title "first try" 'GREETING:Type anything'
Fill in GREETING here:

  http://localhost:17892/f/tix3LHBbmj04B0XcXE6BsA

Check code: B8D5-B69E (the page must show the same code)
Expires in 30 min.

Request id: _TqE-pcqpJ8_VC1Dp-zSPg. Next: envpaste wait _TqE-pcqpJ8_VC1Dp-zSPg
$ envpaste wait _TqE-pcqpJ8_VC1Dp-zSPg
Filled: GREETING
Next: envpaste pull _TqE-pcqpJ8_VC1Dp-zSPg --out .env
$ envpaste pull _TqE-pcqpJ8_VC1Dp-zSPg --out /tmp/first-try.env
Wrote GREETING to /tmp/first-try.env
```

Then ask your agent for something that needs a key, like "add Stripe checkout to this app".

### Agent permissions

The CLI needs network access and write access to its state folder, `~/.local/state/envpaste`.

- **Claude Code:** allow `Bash(envpaste:*)` in your permissions to skip a prompt per command.
- **Codex** in the `workspace-write` sandbox: create the folder (`mkdir -p ~/.local/state/envpaste`)
  and add to `~/.codex/config.toml`:

  ```toml
  [sandbox_workspace_write]
  network_access = true
  writable_roots = ["/home/you/.local/state/envpaste"]
  ```

  `codex exec` runs read-only unless you pass `--sandbox workspace-write`.

### Other setups

- **Phone or another computer:** fill links need HTTPS there. [deploy/](deploy/README.md) has
  Tailscale, Caddy and Traefik setups.
- **A server that already runs elsewhere:** install only the CLI, then put `ENVPASTE_URL` and
  `ENVPASTE_TOKEN` in `~/.config/envpaste/env`:

  ```sh
  curl -fsSL https://raw.githubusercontent.com/darksiderkos/envpaste/main/install.sh | sh
  ```

  It checks the binary's SHA-256 before installing it.
- **The skill by hand:** copy [`skills/envpaste/SKILL.md`](skills/envpaste/SKILL.md) to
  `~/.claude/skills/envpaste/` (Claude Code) or `~/.agents/skills/envpaste/` (Codex), or into a
  repo's `.claude/skills/envpaste/` or `.agents/skills/envpaste/` for one project.
- **Windows:** run the server with Docker as in [deploy/](deploy/README.md) and download
  `envpaste-x86_64-pc-windows-msvc.exe` from [Releases](https://github.com/darksiderkos/envpaste/releases).
- **From source:** `cargo install --locked --git https://github.com/darksiderkos/envpaste envpaste`.
- **Remove everything:** `docker rm -f envpaste`, then
  `rm -rf ~/.local/bin/envpaste ~/.config/envpaste ~/.local/state/envpaste ~/.claude/skills/envpaste ~/.agents/skills/envpaste`.

## Using the CLI

```
envpaste request NAME[?][:hint] ... [--title TEXT] [--ttl 30m] [--reads 3]
                 [--pattern NAME=REGEX] [--notify URL] [--notify-format text|ntfy|json]
                 [--no-notify] [--json]
envpaste wait ID [--timeout 10m] [--json]      exit 0 filled, 2 gone, 3 timeout
envpaste status ID [--json]
envpaste pull ID --out FILE                    merge into a dotenv file
envpaste pull ID --stdout [--format env|export|json|raw] [--key NAME]
envpaste cancel ID
envpaste gen NAME ... --out FILE [--length 32] [--charset alnum|hex|base64url] [--force]
```

- `NAME?` marks an optional key. Text after `:` is a hint shown under the field, such as where to
  find the value. `--pattern` shows a warning on the page when a value looks wrong; it doesn't
  block sending.
- `pull --out` replaces existing `NAME=` lines, appends new ones and keeps everything else. A new
  file gets mode 0600; an existing one keeps its mode. `pull` prints values only with `--stdout`,
  for piping: `envpaste pull ID --stdout --format raw --key TOKEN | gh secret set TOKEN`.
- `gen` writes random values for secrets nobody has to look up, like a database password or a JWT
  signing key. It refuses to overwrite an existing name without `--force`.
- The private key and pickup token for each request stay in `~/.local/state/envpaste/`
  (mode 0600), so the agent only handles the request id.

Settings come from the environment or from `KEY=value` lines in `~/.config/envpaste/env`
(`%APPDATA%\envpaste\env` on Windows, or the path in `ENVPASTE_CONFIG`):

| Name | Meaning |
|---|---|
| `ENVPASTE_URL` | The server, e.g. `https://envpaste.example.com` |
| `ENVPASTE_TOKEN` | Your agent token |
| `ENVPASTE_NOTIFY` | Optional webhook that gets each new link |
| `ENVPASTE_NOTIFY_FORMAT` | `text` (default), `ntfy` or `json` |

### Getting the link on your phone

Set `ENVPASTE_NOTIFY=https://ntfy.sh/<a-long-random-topic>` and `ENVPASTE_NOTIFY_FORMAT=ntfy`, and
subscribe to that topic in the ntfy app: each request becomes a push notification you can tap. The
`json` format posts `{title, url, check_code, expires_at, keys}` for your own hooks. A link can't
read anything, but whoever opens it first can fill it, so use a topic nobody can guess or your own
ntfy server.

## Running the server

| Variable | Default | Meaning |
|---|---|---|
| `ENVPASTE_PUBLIC_URL` | required | Base URL in fill links |
| `ENVPASTE_AGENT_TOKENS` | required | `label:token[,label:token...]`; tokens at least 16 characters; the label shows on the page |
| `ENVPASTE_LISTEN` | `0.0.0.0:8080` | |
| `ENVPASTE_DEFAULT_TTL` / `ENVPASTE_MAX_TTL` | `30m` / `24h` | How long a link works |
| `ENVPASTE_DEFAULT_READS` / `ENVPASTE_MAX_READS` | `3` / `10` | Pickups before the answer is wiped |
| `ENVPASTE_MAX_OPEN` | `100` | Open requests at once |

The image is `FROM scratch`, runs as an unprivileged user and works with a read-only root
filesystem. It keeps no logs of tokens, links or payloads and makes no outbound connections.
Restarting it drops every open request. Put it behind a reverse proxy that terminates TLS:
[deploy/](deploy/README.md) has examples.

## Security

envpaste protects against:

- secret values in chats, transcripts and the model's context, as long as the agent follows the
  skill;
- a server leak: the server holds only ciphertext, only in memory, only for minutes;
- a leaked link: it works once, and reading the answer needs the pickup token and the private key,
  which never leave the agent's machine.

The **check code** is derived from the agent's public key. The agent prints it, the page shows it;
if they match, your browser is encrypting to your agent's key.

It does not protect against:

- an agent with a shell reading the file afterwards (`cat .env`); the skill keeps it to names, but
  that is a convention, not a wall;
- whoever runs the server: they could serve a modified page. Run your own;
- a compromised browser or agent machine.

The full design, wire format and threat model are in [DESIGN.md](DESIGN.md).

## Development

Rust and Node, no local Rust toolchain needed: [AGENTS.md](AGENTS.md) lists the build and test
commands, including a headless-browser end-to-end test against the real image.

## License

[MIT](LICENSE)
