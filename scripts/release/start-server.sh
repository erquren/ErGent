#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
if [ "${ERGENT_AUTO_UPDATE:-}" = idle ]; then
    exec python3 ./auto_update.py server "$@"
fi
exec ./ergent-server run --web "$PWD/web" "$@"
