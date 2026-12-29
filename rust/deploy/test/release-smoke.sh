#!/usr/bin/env bash
# Installs the files of a release as they will be published, with their real images
# and program. Only the registry and the signing key are this job's own. The release
# workflow runs it on both processors, before anybody is asked to publish.
set -euo pipefail
release=${RELEASE:?the files of the release} images=${IMAGES:?its images} share=${SHARE:?}
program=${PROGRAM:?the program for this machine} version=${VERSION:?}

step() { printf '\n=== %s\n' "$*"; }
fail() { printf 'FAILED: %s\n' "$*" >&2; exit 1; }

step 'the scripts name exactly these programs'
for name in "$release"/auloractl-*; do
  digest=$(sha256sum "$name" | cut -d' ' -f1)
  grep -hqF "$digest  ${name##*/}" "$release/install.sh" "$release/install.ps1" ||
    fail "no script takes ${name##*/}"
done
install -m 755 "$release/$program" "$share/auloractl"
[ "$("$share/auloractl" version)" = "$version" ]

step 'its images, in a registry of this job'
# shellcheck source=wait.sh
. "$(dirname "$0")/wait.sh"
docker run -d --name registry -p 127.0.0.1:5000:5000 \
  registry:3.0.0@sha256:6c5666b861f3505b116bb9aa9b25175e71210414bd010d92035ff64018f9457e
wait_for_container registry curl -fsS --max-time 5 http://127.0.0.1:5000/v2/
for image in proxy push server speech tools; do
  skopeo copy --all --preserve-digests --dest-tls-verify=false \
    "oci:$images/$image:$version" "docker://127.0.0.1:5000/aulora-$image:$version"
done

step 'its manifest, with that registry and a key of this job'
python3 -I - "$release/aulora-server.json" "$share/first.json" <<'PY'
import json, re, sys
manifest = json.load(open(sys.argv[1]))
for name, image in manifest["images"].items():
    here = re.sub(r"^ghcr\.io/[^/]+/", "127.0.0.1:5000/", image)
    assert here != image and re.search(r"@sha256:[0-9a-f]{64}$", here), image
    manifest["images"][name] = here
json.dump(manifest, open(sys.argv[2], "w"))
PY
keys=$("$share/auloractl" release new-key)
private=$(sed -n 's/^AULORA_RELEASE_PRIVATE_KEY=//p' <<<"$keys")
echo "::add-mask::$private"
sed -n 's/^AULORA_RELEASE_PUBLIC_KEY=//p' <<<"$keys" > "$share/public-key"
AULORA_RELEASE_PRIVATE_KEY=$private "$share/auloractl" release sign "$share/first.json"
unset private keys

# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"
api=http://localhost:8080
answers > "$work/answers"
# Otherwise the first owner's server makes one by itself, in the middle of this.
echo BACKUP_ENABLED=false >> "$work/answers"
clean_install
get $api/v2/config | has "\"version\":\"$version\"" || fail 'another version runs'

step 'its web client is there, and packed'
get $api/ > "$work/page"
program=$(sed -n 's|.* href="\(/assets/app\.[0-9a-f]*\.wasm\)".*|\1|p' "$work/page")
[ -n "$program" ] || { cat "$work/page"; fail 'the page starts no program'; }
get -f -H 'Accept-Encoding: br' -D "$work/headers" -o /dev/null "$api$program"
grep -qi '^content-encoding: br' "$work/headers"
grep -qi '^content-type: application/wasm' "$work/headers"

step 'somebody can use it'
python3 -I "$here/owner.py" $api "$(setup_token)" > "$work/session"
python3 -I "$here/live.py" localhost 8080 "$(cat "$work/session")"
ctl check
made=$(ctl backup | tail -n 1)
[[ $made =~ ^[0-9]{8}T[0-9]{6}Z$ ]] || fail "a backup names itself $made"
operator restore "$made" > "$work/report" || { cat "$work/report"; fail 'its backup is damaged'; }

step 'the published Compose file is the one that was installed'
cmp "$release/aulora-compose.yaml" "$site/compose.yaml"
