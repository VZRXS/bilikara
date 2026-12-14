#!/usr/bin/env bash
set -eu

export DEBUG_LOG="${DEBUG_LOG:-1}"
script_directory="$(cd "$(dirname "$0")" && pwd)"
exec python3 "$script_directory/../deprecated/run_source.py" -m bilikara "$@"
