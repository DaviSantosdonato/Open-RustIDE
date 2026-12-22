#!/usr/bin/env bash
# Sets the version of this build and prints it: the first two numbers of Cargo.toml and the given
# one last. Usage: pacote/versao.sh 12
set -euo pipefail
atual=$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)
nova="${atual%.*}.$1"
if [ "$atual" != "$nova" ]; then
  # Only the first match, the workspace's own version. perl because sed -i differs on macOS.
  perl -0pi -e 's/^version = "[^"]*"/version = "'"$nova"'"/m' Cargo.toml
  # The lock file lists our own crates with their version; nothing else in it changes.
  if command -v cargo > /dev/null; then cargo update --workspace --quiet; fi
fi
echo "$nova"
