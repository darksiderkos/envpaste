#!/bin/sh
# Builds the server image, runs it read-only, and drives the fill page in headless Chromium.
# Screenshots go to target/e2e/.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
pw=$(sed -n 's/.*"playwright": "\([0-9.]*\)".*/\1/p' "$root/tests/e2e/package.json")
token=e2e-token-0123456789

docker build -q -t envpaste:e2e "$root" >/dev/null
# The CLI plays the agent. Built in the alpine dev image, so it is a static musl binary.
"$root/scripts/cargo.sh" build -q --release -p envpaste
docker rm -f envpaste-e2e >/dev/null 2>&1 || true
docker run -d --name envpaste-e2e --read-only -p 127.0.0.1::8080 \
  -e ENVPASTE_PUBLIC_URL=http://localhost:0 -e ENVPASTE_AGENT_TOKENS=e2e:$token envpaste:e2e >/dev/null
trap 'docker rm -f envpaste-e2e >/dev/null 2>&1' EXIT
port=$(docker port envpaste-e2e 8080 | head -1 | cut -d: -f2)
# The fill URL must match the mapped port, so restart with the right public URL.
docker rm -f envpaste-e2e >/dev/null
docker run -d --name envpaste-e2e --read-only -p 127.0.0.1:$port:8080 \
  -e ENVPASTE_PUBLIC_URL=http://localhost:$port -e ENVPASTE_AGENT_TOKENS=e2e:$token envpaste:e2e >/dev/null

mkdir -p "$root/target/e2e"
docker run --rm --network host --user "$(id -u):$(id -g)" -e HOME=/tmp \
  -e ENVPASTE_URL=http://localhost:$port -e ENVPASTE_TOKEN=$token -e SHOT_DIR=/src/target/e2e \
  -e ENVPASTE_CLI=/src/target/release/envpaste \
  -v "$root:/src" -w /src/tests/e2e "mcr.microsoft.com/playwright:v$pw-noble" \
  sh -c 'npm install --no-package-lock --no-audit --no-fund --silent && node fill.mjs'
