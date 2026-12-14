#!/bin/sh
# Run cargo in a container, as the current user, with the repo mounted at /src.
# Usage: scripts/cargo.sh test | scripts/cargo.sh clippy --all-targets | ...
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
image=envpaste-dev
if ! docker image inspect "$image" >/dev/null 2>&1; then
  docker build -q -t "$image" -f "$root/scripts/dev.Dockerfile" "$root/scripts" >/dev/null
fi
tty=""; [ -t 1 ] && tty="-t"
exec docker run --rm -i $tty --user "$(id -u):$(id -g)" \
  -e HOME=/tmp -e CARGO_HOME=/src/target/.cargo-home \
  -v "$root:/src" -w /src "$image" cargo "$@"
