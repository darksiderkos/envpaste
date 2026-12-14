# Deploying envpaste

The server is one small container. It keeps everything in memory, needs no volume and makes no
outbound connections. The fill page encrypts with WebCrypto, which browsers allow only in a secure
context, so people must reach it over **HTTPS** (or `http://localhost` on the same machine).

The compose options below start from a settings file:

```sh
cp envpaste.env.example envpaste.env && chmod 600 envpaste.env
openssl rand -hex 32    # paste into ENVPASTE_AGENT_TOKENS, then set ENVPASTE_PUBLIC_URL
```

## Only on this machine

The agent and your browser run on one computer. `http://localhost` counts as secure. The
[`setup.sh`](../README.md#quick-start) one-liner does this for you, with the CLI and the skill. By
hand, this starts the server and writes the CLI's settings:

```sh
token=$(openssl rand -hex 32)
docker run -d --name envpaste --restart unless-stopped --read-only --cap-drop ALL \
  -p 127.0.0.1:17892:8080 \
  -e ENVPASTE_PUBLIC_URL=http://localhost:17892 \
  -e ENVPASTE_AGENT_TOKENS="laptop:$token" \
  ghcr.io/darksiderkos/envpaste:latest
mkdir -p ~/.config/envpaste
printf 'ENVPASTE_URL=http://localhost:17892\nENVPASTE_TOKEN=%s\n' "$token" > ~/.config/envpaste/env
chmod 600 ~/.config/envpaste/env
```

## Your tailnet (Tailscale)

Open links from your phone or another laptop, with nothing exposed to the internet. Tailscale adds
HTTPS with its own certificate (turn on MagicDNS and HTTPS certificates for the tailnet):

```sh
tailscale serve --bg 17892   # prints https://<machine>.<tailnet>.ts.net
```

Start the container as in the previous section, with `ENVPASTE_PUBLIC_URL` set to that address.
The CLI on this machine can keep `ENVPASTE_URL=http://localhost:17892`.

## A domain with Caddy

`compose.caddy.yaml` and `Caddyfile`: Caddy gets the certificate. Put your domain in `Caddyfile`,
set `ENVPASTE_PUBLIC_URL=https://<domain>` in `envpaste.env`, then
`docker compose -f compose.caddy.yaml up -d`.

## Behind Traefik

`compose.traefik.yaml`: labels for an existing Traefik on an external `proxy` network. Change the
host, entrypoint and certresolver names to yours.

## Checks

- `curl -s https://<domain>/healthz` prints `ok`.
- The image has a built-in healthcheck (`/envpaste-server --healthcheck`).
- Keep proxy access logs off for this host, or strip paths: a fill link's token is in the path.
