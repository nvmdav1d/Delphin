#!/usr/bin/env bash
set -euo pipefail

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/delphin-first-start.XXXXXX")"
echo "Launching Delphin first-start setup in isolated dev config dir:"
echo "  DELPHIN_CONFIG_DIR=$TMP_DIR"
echo "(Your ~/.config/delphin/config.toml will not be modified.)"

DELPHIN_CONFIG_DIR="$TMP_DIR" cargo run -p delphin -- --first-start "$@"
