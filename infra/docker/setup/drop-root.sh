# shellcheck shell=bash
# Sourced by the short root bootstraps of the setup and backup images.

# Replaces this process with a command run as aulora, which has no capabilities
# and no way to get any: `drop_root <command> [arguments]`.
drop_root() {
  exec setpriv --reuid=aulora --regid=aulora --init-groups \
    --bounding-set=-all --inh-caps=-all --ambient-caps=-all --no-new-privs "$@"
}
