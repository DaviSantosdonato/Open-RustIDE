#!/usr/bin/env bash
# Prints the release notes: the downloads, what the last commit changed and what is new in this
# series (docs/notas/vX.Y.md). Usage: pacote/notas.sh 0.4.12
set -euo pipefail
v="$1"
# The GitLab pipeline sets BASE to its own download address and SEM_MAC, as it builds no macOS file.
base="${BASE:-https://github.com/OpenWorld-lab/Open-RustIDE/releases/download/v$v}"
mac="| \`open-rustide-macos.app.zip\` | macOS, Apple Silicon e Intel. Entra na lista abaixo um pouco depois dos outros |"
[ -z "${SEM_MAC:-}" ] || mac="| macOS | ainda não sai por aqui |"
titulo=$(git log -1 --format=%s)
corpo=$(git log -1 --format=%b | grep -v '^Co-Authored-By:' || true)
# A merge's own title says nothing: the pull request's title is in the body.
if [[ "$titulo" == Merge* && -n "$corpo" ]]; then
  titulo=$(printf '%s\n' "$corpo" | sed '/^$/d' | head -n 1)
  corpo=""
fi
cat <<FIM
### [Baixar para Windows (.exe)]($base/open-rustide-windows-x64.exe)

É só baixar e abrir. Depois disso, o app se atualiza sozinho.

## Nesta versão

**$titulo**

$corpo

FIM
serie="docs/notas/v${v%.*}.md"
if [ -f "$serie" ]; then
  cat "$serie"
  echo
fi
cat <<FIM
## Downloads

| Arquivo | Sistema |
| --- | --- |
| [\`open-rustide-windows-x64.exe\`]($base/open-rustide-windows-x64.exe) | Windows 10 e 11, 64 bits |
| [\`open-rustide-linux-x64\`]($base/open-rustide-linux-x64) | Linux, 64 bits (rode \`chmod +x\` antes) |
$mac

\`SHA256SUMS.txt\` traz a soma de cada arquivo. Os executáveis ainda não são assinados. No Windows, clique em *Mais informações* e *Executar assim mesmo*. No macOS, libere em *Ajustes do Sistema › Privacidade e Segurança*.
FIM
