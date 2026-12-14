#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")"
exec python3 deprecated/run_source.py -m bilikara "$@"
