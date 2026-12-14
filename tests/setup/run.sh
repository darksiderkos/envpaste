#!/bin/sh
# Tests setup.sh in a throwaway HOME: a first run, a re-run that must keep the token and the
# container, and a port change that must replace the container but keep the token.
# Usage: tests/setup/run.sh IMAGE   (needs target/release/envpaste, e.g. from scripts/e2e.sh)
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
image=${1:?usage: tests/setup/run.sh IMAGE}
name=envpaste-setup-test
work=$(mktemp -d)
trap 'docker rm -f $name > /dev/null 2>&1; rm -rf "$work"' EXIT

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) target=x86_64-unknown-linux-musl ;;
  Linux-aarch64) target=aarch64-unknown-linux-musl ;;
  *) echo "setup test runs on Linux only" >&2; exit 1 ;;
esac
mkdir -p "$work/rel" "$work/home/.claude"
cp "$root/target/release/envpaste" "$work/rel/envpaste-$target"
(cd "$work/rel" && sha256sum "envpaste-$target" > SHA256SUMS)

run_setup() {
  env -u XDG_CONFIG_HOME -u XDG_STATE_HOME -u ENVPASTE_CONFIG -u ENVPASTE_URL -u ENVPASTE_TOKEN \
    HOME="$work/home" DOCKER_CONFIG="${DOCKER_CONFIG:-$HOME/.docker}" \
    ENVPASTE_IMAGE="$image" ENVPASTE_CONTAINER=$name ENVPASTE_PORT="$1" \
    ENVPASTE_DOWNLOAD_BASE="file://$work/rel" sh "$root/setup.sh" > "$work/out" 2>&1 \
    || { cat "$work/out"; exit 1; }
}
cli() { env -u XDG_CONFIG_HOME -u XDG_STATE_HOME HOME="$work/home" "$work/home/.local/bin/envpaste" "$@"; }
check() { "$@" || { echo "setup test failed: $*" >&2; cat "$work/out"; exit 1; }; }
config=$work/home/.config/envpaste/env

run_setup 18765
check test "$(stat -c %a "$config")" = 600
check grep -qx 'ENVPASTE_URL=http://localhost:18765' "$config"
check test -s "$work/home/.claude/skills/envpaste/SKILL.md"
check test ! -e "$work/home/.agents"
id=$(cli request --json 'A:first run' | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
check test -n "$id"
first=$(docker container inspect $name --format '{{.Id}}')
before=$(cat "$config")

run_setup 18765
check grep -q 'already up to date' "$work/out"
check test "$(cat "$config")" = "$before"
check test "$(docker container inspect $name --format '{{.Id}}')" = "$first"
cli status "$id" | grep -q '^Pending' || check false "request survives a re-run"

run_setup 18766
check grep -q 'replacing the container' "$work/out"
check grep -qx 'ENVPASTE_URL=http://localhost:18766' "$config"
check test "$(grep '^ENVPASTE_TOKEN=' "$config")" = "$(echo "$before" | grep '^ENVPASTE_TOKEN=')"
cli request --json B > /dev/null || check false "the old token works after a port change"
echo "setup ok"
