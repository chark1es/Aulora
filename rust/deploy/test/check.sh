#!/usr/bin/env bash
# Finds pipes that end a script although nothing is wrong, before a stack test needs
# 40 minutes to find them. All of these scripts use `pipefail`:
# - `diff` says 1 when two files differ, and that is then the result of the whole pipe.
#   Write into a file, with `|| [ $? = 1 ]` behind it.
# - `head`, `grep -q` and `grep -m` stop reading early. What writes to them can then die
#   of it. `has` in lib.sh reads to the end, and so do `awk` and `sed -n`.
set -euo pipefail
cd "$(dirname "$0")/.."
risky='(^|[^[:alnum:]_])diff [^|]*[|][^|]|[^|][|] *(head|grep +([^|]* )?-[[:alpha:]]*[qm])'
found=0
for script in install.sh proxy/*.sh release/*.sh tools/*.sh test/*.sh; do
  if [ "$script" = test/check.sh ]; then continue; fi
  if grep -nE "$risky" "$script" > /dev/null; then
    grep -nE "$risky" "$script" | sed "s|^|$script:|"
    found=1
  fi
done
if [ "$found" = 1 ]; then
  echo 'These pipes can fail although nothing is wrong. test/check.sh says what to do instead.' >&2
  exit 1
fi
