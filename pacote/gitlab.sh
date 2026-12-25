#!/bin/sh
# As versoes no GitLab, usado pelo .gitlab-ci.yml.
#   gitlab.sh proxima [0.4]                           o numero da proxima versao (0.4 prende a serie)
#   gitlab.sh publicar PACOTE VERSAO TITULO NOTAS DIR  envia os arquivos de DIR e cria a versao
# A versao so aparece depois que todos os arquivos subiram: ninguem baixa pela metade.
set -eu

proxima() {
  serie="${1:-}"
  # le as tags do servidor, e nao da copia baixada, que vem sem elas
  ultima=$(git ls-remote --tags --refs "${ORIGEM:-origin}" 'v*' | sed 's#.*refs/tags/v##' |
    grep -E '^[0-9]+\.[0-9]+\.[0-9]+$' | { [ -z "$serie" ] && cat || grep "^$(echo "$serie" | sed 's/\./\\./')\." || true; } |
    sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)
  if [ -n "$ultima" ]; then
    echo "${ultima%.*}.$((${ultima##*.} + 1))"
  else
    echo "${serie:-0.0}.1"
  fi
}

publicar() {
  pacote="$1" versao="$2" titulo="$3" notas="$4" dir="$5"
  (cd "$dir" && rm -f SHA256SUMS.txt && sha256sum -- * > SHA256SUMS.txt && cat SHA256SUMS.txt)
  api="$CI_API_V4_URL/projects/$CI_PROJECT_ID"
  links='[]'
  for f in "$dir"/*; do
    nome=$(basename "$f")
    url="$api/packages/generic/$pacote/$versao/$nome"
    curl --fail-with-body -sS --retry 3 --header "JOB-TOKEN: $CI_JOB_TOKEN" --upload-file "$f" "$url"
    echo
    links=$(echo "$links" | jq --arg n "$nome" --arg u "$url" '. + [{name: $n, url: $u, direct_asset_path: "/\($n)", link_type: "package"}]')
  done
  jq -n --arg tag "v$versao" --arg ref "$CI_COMMIT_SHA" --arg nome "$titulo" --rawfile texto "$notas" --argjson links "$links" \
    '{tag_name: $tag, ref: $ref, name: $nome, description: $texto, assets: {links: $links}}' |
    curl --fail-with-body -sS --header "JOB-TOKEN: $CI_JOB_TOKEN" --header 'Content-Type: application/json' --data @- "$api/releases"
}

case "${1:-}" in
  proxima) shift; proxima "$@" ;;
  publicar) shift; publicar "$@" ;;
  *) echo "uso: gitlab.sh proxima [serie] | publicar PACOTE VERSAO TITULO NOTAS DIR" >&2; exit 1 ;;
esac
