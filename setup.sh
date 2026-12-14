#!/bin/sh
# One-step local setup for envpaste:
#   curl -fsSL https://raw.githubusercontent.com/darksiderkos/envpaste/main/setup.sh | sh
#
# Starts the server in Docker on http://localhost:17892, installs the CLI, connects the two with a
# fresh agent token and installs the skill for Claude Code and Codex. Run it again to update: the
# server image is refreshed and the token is kept.
#
# Options, as environment variables:
#   ENVPASTE_PORT       local port (default 17892)
#   ENVPASTE_IMAGE      server image (default ghcr.io/darksiderkos/envpaste:latest)
#   ENVPASTE_VERSION    CLI release and skill version, like v0.1.0 (default: latest)
#   ENVPASTE_CONTAINER  container name (default envpaste)
#   ENVPASTE_INSTALL_DIR, ENVPASTE_DOWNLOAD_BASE: passed on to install.sh
set -eu

repo=darksiderkos/envpaste
port=${ENVPASTE_PORT:-17892}
image=${ENVPASTE_IMAGE:-ghcr.io/$repo:latest}
name=${ENVPASTE_CONTAINER:-envpaste}
version=${ENVPASTE_VERSION:-latest}
url=http://localhost:$port
config=${ENVPASTE_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/envpaste/env}
bin=${ENVPASTE_INSTALL_DIR:-$HOME/.local/bin}/envpaste
mark=dev.envpaste.setup
ref=main
[ "$version" = latest ] || ref=$version
raw=https://raw.githubusercontent.com/$repo/$ref

say() { printf '%s\n' "$*"; }
fail() {
  printf 'envpaste setup: %s\n' "$*" >&2
  exit 1
}

# Run from a checkout, use its files; piped from curl, download them.
here=""
case "$0" in *setup.sh) here=$(cd "$(dirname "$0")" && pwd) ;; esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# local_or_download PATH-IN-REPO DEST: copies from the checkout, or downloads from GitHub.
local_or_download() {
  if [ -n "$here" ] && [ -f "$here/$1" ]; then
    cp "$here/$1" "$2"
  else
    curl -fsSL -o "$2" "$raw/$1" || fail "can't download $raw/$1"
  fi
}

command -v curl > /dev/null || fail "curl is needed"
command -v docker > /dev/null || fail "Docker is needed: https://docs.docker.com/get-docker/"
docker info > /dev/null 2>&1 || fail "Docker is installed but not running, or this user can't use it"

say "1/4 Server"
docker pull -q "$image" > /dev/null 2>&1 \
  || docker image inspect "$image" > /dev/null 2>&1 \
  || fail "can't pull $image"

token=""
start=yes
if docker container inspect "$name" > /dev/null 2>&1; then
  [ "$(docker container inspect "$name" --format "{{index .Config.Labels \"$mark\"}}")" = 1 ] \
    || fail "a container named $name exists and this script didn't make it; set ENVPASTE_CONTAINER to another name"
  env=$(docker container inspect "$name" --format '{{range .Config.Env}}{{println .}}{{end}}')
  token=$(printf '%s\n' "$env" | sed -n 's/^ENVPASTE_AGENT_TOKENS=[^:]*://p')
  same_image=$([ "$(docker container inspect "$name" --format '{{.Image}}')" = "$(docker image inspect "$image" --format '{{.Id}}')" ] && echo yes || echo no)
  same_url=$(printf '%s\n' "$env" | grep -qxF "ENVPASTE_PUBLIC_URL=$url" && echo yes || echo no)
  if [ "$same_image" = yes ] && [ "$same_url" = yes ] && [ -n "$token" ]; then
    docker start "$name" > /dev/null
    start=no
    say "    already up to date"
  else
    say "    replacing the container (new image or port; open requests are dropped)"
    docker rm -f "$name" > /dev/null
  fi
fi

if [ "$start" = yes ]; then
  [ -n "$token" ] || token=$(od -An -tx1 -N32 /dev/urandom | tr -d ' \n')
  label=$(hostname 2> /dev/null | cut -d. -f1 | tr -cd 'A-Za-z0-9_.-' | cut -c1-64)
  [ -n "$label" ] || label=local
  envfile=$tmp/server.env
  (umask 077 && : > "$envfile")
  printf 'ENVPASTE_PUBLIC_URL=%s\nENVPASTE_AGENT_TOKENS=%s:%s\n' "$url" "$label" "$token" > "$envfile"
  docker run -d --name "$name" --label "$mark=1" --restart unless-stopped \
    --read-only --cap-drop ALL --security-opt no-new-privileges \
    -p "127.0.0.1:$port:8080" --env-file "$envfile" "$image" > /dev/null \
    || fail "the server didn't start. If port $port is taken, run again with another, like ENVPASTE_PORT=17893"
  rm -f "$envfile"
fi

i=0
until curl -fsS "$url/healthz" > /dev/null 2>&1; do
  i=$((i + 1))
  [ "$i" -lt 20 ] || fail "the server doesn't answer at $url; see: docker logs $name"
  sleep 0.5
done
say "    running at $url"

say "2/4 CLI"
local_or_download install.sh "$tmp/install.sh"
if ! sh "$tmp/install.sh" > "$tmp/install.log" 2>&1; then
  cat "$tmp/install.log" >&2
  fail "the CLI didn't install"
fi
sed 's/^/    /' "$tmp/install.log"

say "3/4 Settings"
config_dir=$(dirname "$config")
current=""
[ -f "$config" ] && current=$(sed -n 's/^ENVPASTE_URL=//p' "$config" | tail -1)
case "$current" in
  "" | http://localhost:* | http://127.0.0.1:*)
    mkdir -p "$config_dir"
    chmod 700 "$config_dir"
    new_config=$(mktemp "$config_dir/env.XXXXXX")
    {
      if [ -f "$config" ]; then grep -v -e '^ENVPASTE_URL=' -e '^ENVPASTE_TOKEN=' "$config" || true; fi
      printf 'ENVPASTE_URL=%s\nENVPASTE_TOKEN=%s\n' "$url" "$token"
    } > "$new_config"
    chmod 600 "$new_config"
    mv "$new_config" "$config"
    say "    $config"
    ;;
  *)
    say "    $config points at $current; leaving it."
    say "    To use this server instead, set ENVPASTE_URL=$url and the token from: docker inspect $name"
    ;;
esac

say "4/4 Skill"
targets=""
[ -d "$HOME/.claude" ] && targets="$targets $HOME/.claude/skills/envpaste"
{ [ -d "$HOME/.codex" ] || [ -d "$HOME/.agents" ]; } && targets="$targets $HOME/.agents/skills/envpaste"
[ -n "$targets" ] || targets="$HOME/.claude/skills/envpaste $HOME/.agents/skills/envpaste"
for dir in $targets; do
  if [ -L "$dir" ]; then
    say "    $dir is a link; leaving it"
    continue
  fi
  mkdir -p "$dir"
  [ -s "$tmp/SKILL.md" ] || local_or_download skills/envpaste/SKILL.md "$tmp/SKILL.md"
  cp "$tmp/SKILL.md" "$dir/SKILL.md"
  say "    $dir"
done

say ""
cli=$bin
[ "$(command -v envpaste 2> /dev/null)" = "$bin" ] && cli=envpaste
say "Ready. Try it:"
say "  $cli request --title 'first try' 'GREETING:Type anything'"
say "Or ask your agent for something that needs an API key."
say "Opening links on a phone or another computer needs HTTPS: https://github.com/$repo/tree/main/deploy"
case "$targets" in
  *.agents*) say "Codex in the workspace-write sandbox needs network access for envpaste: see the README." ;;
esac
