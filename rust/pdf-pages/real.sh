#!/usr/bin/env bash
# real.sh <folder>: the files of real.sha256, and what Poppler makes of their first two pages
# with the fonts of this system, 800 pixels wide. A file that has changed is left out.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1/files" "$1/reference"
cd "$1"
get() {
  local name; name=$(basename "$3")
  curl -fsSL --retry 3 -m 120 -o "files/$name" "$3" || { echo "::notice::$name can't be fetched"; rm -f "files/$name"; return 0; }
  if [[ "$(sha256sum < "files/$name")" != "$1  -" ]]; then
    echo "::notice::$name is another file by now"; rm "files/$name"
  fi
}
export -f get
grep -v '^#' "$here/real.sha256" | xargs -P 8 -L 1 bash -c 'get "$@"' _
for file in files/*.pdf; do
  name=$(basename "$file" .pdf)
  for page in 1 2; do
    pdftoppm -f "$page" -l "$page" -singlefile -cropbox -scale-to-x 800 -scale-to-y -1 -png "$file" "reference/$name-$page" 2>/dev/null || true
    pdftotext -f "$page" -l "$page" "$file" "reference/$name-$page.txt" 2>/dev/null || true
  done
done
