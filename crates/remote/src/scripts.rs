//! What runs in the other computer: plain `sh` with the tools every Linux and macOS has. Nothing
//! is installed there.

use rustide_rpc::ssh::quote;

/// `stamp FILE` says size, change of content and change of the file itself. The three common
/// kinds of tools (GNU, BSD and the small ones of BusyBox) say it each in its way.
const STAMP: &str = r#"if find . -maxdepth 0 -printf '' >/dev/null 2>&1; then K=gnu
elif stat -c %s . >/dev/null 2>&1; then K=box
else K=bsd; fi
stamp() {
  case $K in
  gnu) find "$1" -maxdepth 0 -printf '%s %T@ %C@' ;;
  box) stat -c '%s %Y %Z' "$1" ;;
  *) stat -f '%z %Fm %Fc' "$1" ;;
  esac
}
"#;

/// Lists files, folders and links, unless the list is the same `last` one. `skip` are names of
/// folders that are left there.
pub fn list(path: &str, skip: &[String], last: &str) -> String {
    let names = skip.iter().map(|n| format!("-name {}", quote(n))).collect::<Vec<_>>().join(" -o ");
    let prune = format!("-type d \\( {names} \\) -prune -o");
    format!(
        r#"cd {path} || exit 66
{STAMP}L=$(mktemp "${{TMPDIR:-/tmp}}/rustide.XXXXXX") || exit 1
trap 'rm -f "$L"' EXIT
{{
case $K in
gnu) find . -mindepth 1 {prune} -type f ! -name '.rustide-*' -printf 'f %m %s %T@ %C@ %p\0' -o -type d -printf 'd 0 0 0 0 %p\0' -o -type l -printf 'l 0 0 0 0 %p\0' ;;
box) find . {prune} -type f ! -name '.rustide-*' -exec stat -c 'f %a %s %Y %Z %n' {{}} +
  find . {prune} -type d -exec stat -c 'd 0 0 0 0 %n' {{}} +
  find . {prune} -type l -exec stat -c 'l 0 0 0 0 %n' {{}} + ;;
*) find . {prune} -type f ! -name '.rustide-*' -exec stat -f 'f %Lp %z %Fm %Fc %N' {{}} +
  find . {prune} -type d -exec stat -f 'd 0 0 0 0 %N' {{}} +
  find . {prune} -type l -exec stat -f 'l 0 0 0 0 %N' {{}} + ;;
esac
G=$(git rev-parse --git-dir 2>/dev/null) && {{
  printf 'g 0 0 0 0 '
  for f in HEAD index logs/HEAD FETCH_HEAD MERGE_HEAD; do [ -f "$G/$f" ] && printf '%s,' "$(stamp "$G/$f")"; done
  if [ $K = gnu ]; then printf '\0'; else echo; fi
}}
}} >"$L" 2>/dev/null
S=$(cksum <"$L")
if [ "$S" = {last} ]; then echo =; else echo "$S"; cat "$L"; fi
"#,
        path = quote(path),
        last = quote(last),
    )
}

/// Sends the files named in the input, one a line.
pub fn get(path: &str) -> String {
    format!("cd {} || exit 66\ntar -cf - -T - 2>/dev/null; true\n", quote(path))
}

/// Does what the file `ops` of the package says, a line each: number, what, how the file has to
/// be now (`-`: not there), its permissions and its path. Nothing is done to a file that is not
/// as expected, and one that cannot be written whole stays as it was.
pub fn apply(path: &str) -> String {
    format!(
        r#"cd {path} || exit 66
{STAMP}S=$(mktemp -d "${{TMPDIR:-/tmp}}/rustide.XXXXXX") || exit 1
trap 'rm -rf "$S"' EXIT
tar -xf - -C "$S" || exit 1
now() {{
  if [ -L "$1" ]; then echo link
  elif [ -f "$1" ]; then stamp "$1"
  elif [ -e "$1" ]; then echo other
  else echo -; fi
}}
put() {{
  d=${{2%/*}}
  mkdir -p "$d" || return 1
  t="$d/.rustide-$$-$1"
  if [ ! -e "$2" ]; then
    cat "$S/$1" >"$t" && {{ [ "$3" = - ] || chmod "$3" "$t"; }} && mv -f "$t" "$2" && return 0
  elif [ ! -w "$2" ]; then
    echo "sem permissao para gravar" >&2
  elif [ -O "$2" ] && [ -w "$d" ]; then
    cp -p "$2" "$t" && cat "$S/$1" >"$t" && mv -f "$t" "$2" && return 0
  else
    cp "$2" "$S/old" || return 1
    cat "$S/$1" >"$2" && return 0
    cat "$S/old" >"$2"
  fi
  rm -f "$t" 2>/dev/null
  return 1
}}
while IFS='	' read -r n op want mode f to; do
  is=$(now "$f")
  if [ "$op" != dir ] && [ "$op" != rmdir ] && [ "$op" != mvdir ] && [ "$is" != "$want" ]; then
    echo "$n changed $is"
    continue
  fi
  case $op in
  put) put "$n" "$f" "$mode" ;;
  del) rm -f "$f" ;;
  dir) mkdir -p "$f" ;;
  rmdir) [ ! -d "$f" ] || rmdir "$f" ;;
  mv | mvdir) if [ -e "$to" ] || [ -L "$to" ]; then echo "$to ja existe" >&2; false; else mkdir -p "${{to%/*}}" && mv "$f" "$to"; fi ;;
  esac 2>"$S/err"
  if [ $? = 0 ]; then
    case $op in
    put) echo "$n ok $(stamp "$f")" ;;
    mv) echo "$n ok $(stamp "$to")" ;;
    *) echo "$n ok" ;;
    esac
  else
    echo "$n fail $(tail -n 1 "$S/err")"
  fi
done <"$S/ops"
"#,
        path = quote(path),
    )
}
