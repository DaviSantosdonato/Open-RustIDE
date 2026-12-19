#!/usr/bin/env bash
# Opens a real extension web view in the side bar (offscreen) and checks that a message went
# page -> extension -> page -> extension. Usage: tests/painel-ao-vivo.sh path/to/open-rustide
set -euo pipefail
bin="$1"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/perfil/extensions/exemplo.lateral-1.0.0"
cp tests/fixtures/painel-lateral/* "$tmp/perfil/extensions/exemplo.lateral-1.0.0/"
OPEN_RUSTIDE_DATA_DIR="$tmp/perfil" OPEN_RUSTIDE_TIMING="$tmp/t.txt" \
  "$bin" --screenshot "$tmp/painel.png" --size 1360x860 --scene painel
if grep -q "webview_round_trip (painel ok: oi da barra lateral)" "$tmp/t.txt"; then
  grep webview "$tmp/t.txt"
  echo "painel web ok"
else
  echo "o painel web não respondeu"
  cat "$tmp/t.txt"
  exit 1
fi
