#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
command -v python3 >/dev/null || { echo '需要 Python 3.10+' >&2; exit 1; }
exec python3 -B visualization/serve.py "$@"
