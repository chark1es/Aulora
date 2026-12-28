# shellcheck shell=bash
# Sourced by install.sh and deploy.sh. Works with the Bash and awk of macOS.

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

# Hides secrets in a log that is about to be shown: `mask_secrets <.env file>`.
# It hides the values of secrets in that file, and long values on every line
# that mentions a secret. The line itself stays, because it may be the reason.
mask_secrets() {
  local env_file="$1"
  [ -r "$env_file" ] || env_file=/dev/null
  awk '
    FILENAME == ARGV[1] {
      eq = index($0, "=")
      name = toupper(substr($0, 1, eq - 1))
      value = substr($0, eq + 1)
      gsub(/^[ \t"\047]+|[ \t\r"\047]+$/, "", value)
      if (name !~ /^[ \t]*#/ && name ~ /TOKEN|SECRET|PASSWORD|KEY|JWK/ && length(value) >= 8)
        secrets[++count] = value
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
