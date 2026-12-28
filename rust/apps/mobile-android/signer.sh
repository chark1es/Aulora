# shellcheck shell=bash
# Source this for the keys that packages are signed with, and to say whose key signed one. That
# goes by the fingerprint of its certificate. The names in a certificate prove nothing, because
# anyone can write them into their own.

# The certificate of every 1.x release, which anyone can read in its APK. Android takes an
# update only from the same one.
owner=53eee832ee7a923adaa300b18fb0c72fc142b5130cc32e7321435df8cc11dfe4

# test_key <file> makes a throwaway key there, unless there is one already. Reusing it keeps
# reinstalling possible. Its password is "android", and so is that of the key, "test".
test_key() {
    [[ ! -f $1 ]] || return 0
    mkdir -p "$(dirname "$1")"
    keytool -genkeypair -keystore "$1" -storepass android -alias test -keyalg RSA \
        -keysize 2048 -validity 10000 -dname "CN=Aulora spike test key" >/dev/null
}

# name_signer <what refuses> <fingerprint: hexadecimal, with or without colons>
# With AULORA_RELEASE_BUILD=true, only the owner's will do.
name_signer() {
    local found=${2//:/}
    found=${found,,}
    if [[ ! $found =~ ^[0-9a-f]{64}$ ]]; then
        echo "$1: this is no fingerprint, so a tool has another output now: $2" >&2
        return 1
    elif [[ $found = "$owner" ]]; then
        echo "Signed with the OWNER'S key, $found"
    elif [[ ${AULORA_RELEASE_BUILD:-} = true ]]; then
        echo "$1: a release isn't signed with the owner's key ($owner) but with $found" >&2
        return 1
    else
        echo "Signed with a TEST key, $found. Never distribute it."
    fi
}
