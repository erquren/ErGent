#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
export ERGENT_WEB="${ERGENT_WEB:-$PWD/web}"
exec ./ergent-server run "$@"
