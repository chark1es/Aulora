# shellcheck shell=bash
# Sourced by install.sh and deploy.sh. Works with the Bash and awk of macOS.

# --- values in .env -----------------------------------------------------------
# Compose reads .env with rules of its own: it cuts at " #", drops spaces at the
# end, reads quotes and backslashes, and replaces `$NAME`. These write a value so
# that Compose passes on exactly what was typed, and read it back the same way.
# install/test/env-values.test.mjs and update/test/compose-versions.sh check both
# against the updater's reader and the real Compose.

# Prints a value as it belongs after `KEY=`. It must not contain a line break.
env_quote() {
  case "$1" in
    *[!A-Za-z0-9_@%+:,./=-]*) ;;
    *) printf '%s' "$1"; return 0 ;;
  esac
  printf '"%s"' "$(printf '%s' "$1" | LC_ALL=C sed -e 's/[\\"]/\\&/g' -e 's/[$]/$$/g')"
}

# The reverse, as a function for awk.
ENV_DECODE='
  function decode(value,    quote, out, i, c, n) {
    gsub(/^[ \t]+|[ \t\r]+$/, "", value)
    quote = substr(value, 1, 1)
    if (quote != "\"" && quote != "\047") {
      if ((i = index(value, " #")) > 0) value = substr(value, 1, i - 1)
      sub(/[ \t]+$/, "", value)
      gsub(/[$][$]/, "$", value)
      return value
    }
    out = ""
    for (i = 2; i <= length(value); i++) {
      c = substr(value, i, 1)
      n = substr(value, i + 1, 1)
      if (c == quote) return out
      if (c == "\\" && n == quote) { out = out n; i++ }
      else if (c == "\\" && n == "\\") { out = out (quote == "\"" ? "\\" : "\\\\"); i++ }
      else if (quote == "\"" && (c == "$" || c == "\\") && n == "$") { out = out "$"; i++ }
      else out = out c
    }
    return out
  }
'

# env_get <key> <file>: the last value, or nothing.
env_get() {
  KEY="$1" awk "$ENV_DECODE"'
    BEGIN { active = "^[ \t]*(export[ \t]+)?" ENVIRON["KEY"] "=" }
    $0 ~ active { sub(/^[^=]*=/, ""); found = $0 }
    END { printf "%s", decode(found) }
  ' "$2"
}

# env_set <key> <value> <file>: replaces the active line. Without one it takes the
# place of the commented example, and without that it goes to the end. The new
# file holds every secret of the old one, so it is private from the start.
env_set() {
  local quoted
  quoted="$(env_quote "$2")"
  ( umask 077 && KEY="$1" VALUE="$quoted" awk '
    BEGIN {
      line = ENVIRON["KEY"] "=" ENVIRON["VALUE"]
      active = "^[ \t]*(export[ \t]+)?" ENVIRON["KEY"] "="
      example = "^[ \t]*#[ \t]*" ENVIRON["KEY"] "="
    }
    NR == FNR { if ($0 ~ active) exists = 1; next }
    exists ? $0 ~ active : (!done && $0 ~ example) { print line; done = 1; next }
    { print }
    END { if (!done) print line }
  ' "$3" "$3" > "$3.tmp" ) && mv "$3.tmp" "$3"
}

# Runs a download up to three times, with a short pause that grows, because a
# registry or the network may fail for a moment: `try_download <command…>`.
# Ctrl+C ends the script at once. The scripts also trap it themselves, because
# Compose handles it and then ends like after any other failure.
try_download() {
  local attempt status pause=5
  for attempt in 1 2 3; do
    status=0
    "$@" || status=$?
    [ "$status" != 0 ] || return 0
    [ "$status" != 130 ] || exit 130
    [ "$attempt" != 3 ] || break
    echo "The download failed (attempt $attempt of 3). Trying again in $pause seconds." >&2
    sleep "$pause"
    pause=$((pause * 3))
  done
  return "$status"
}

# Hides secrets in a log that is about to be shown:
# `mask_secrets <.env file> [<password that was typed>]`. It hides the values of
# secrets in that file, that password, and long values on every line that
# mentions a secret. The line itself stays, because it may be the reason.
mask_secrets() {
  local env_file="$1"
  [ -r "$env_file" ] || env_file=/dev/null
  TYPED="${2:-}" awk "$ENV_DECODE"'
    function hide(value) { if (length(value) >= 8) secrets[++count] = value }
    BEGIN { hide(ENVIRON["TYPED"]) }
    FILENAME == ARGV[1] {
      eq = index($0, "=")
      name = toupper(substr($0, 1, eq - 1))
      if (name !~ /^[ \t]*#/ && name ~ /TOKEN|SECRET|PASSWORD|KEY|JWK/) {
        value = substr($0, eq + 1)
        hide(decode(value))
        # As it is written, too: Compose quotes a line that it cannot read.
        gsub(/^[ \t]+|[ \t\r]+$/, "", value)
        if (value ~ /^".*"$/ || value ~ /^\047.*\047$/) value = substr(value, 2, length(value) - 2)
        hide(value)
      }
      next
    }
    {
      line = $0
      for (i = 1; i <= count; i++) {
        kept = ""
        while ((at = index(line, secrets[i])) > 0) {
          kept = kept substr(line, 1, at - 1) "***"
          line = substr(line, at + length(secrets[i]))
        }
        line = kept line
      }
      if (tolower(line) ~ /token|secret|password|key/) {
        kept = ""
        while (match(line, /[A-Za-z0-9_+\/=-]+/)) {
          word = substr(line, RSTART, RLENGTH)
          kept = kept substr(line, 1, RSTART - 1) (RLENGTH >= 20 ? "***" : word)
          line = substr(line, RSTART + RLENGTH)
        }
        line = kept line
      }
      print line
    }
  ' "$env_file" -
}
