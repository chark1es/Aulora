# shellcheck shell=bash
# Source this to say whose key signed a package, by the fingerprint of its certificate. The
# names in a certificate prove nothing, because anyone can write them into their own.
#
# ANDROID_CERT_SHA256 is the owner's fingerprint, and comes from outside like the key. Every
# other key is a test key, and a release refuses it.

# name_signer <what refuses> <fingerprint: hexadecimal, with or without colons>
name_signer() {
    local owner=${ANDROID_CERT_SHA256:-} found=$2
    owner=${owner//:/} found=${found//:/}
    owner=${owner,,} found=${found,,}
    if [[ ! $found =~ ^[0-9a-f]{64}$ ]]; then
        echo "$1: this is no fingerprint, so a tool has another output now: $2" >&2
        return 1
    elif [[ $found = "$owner" ]]; then
        echo "Signed with the OWNER'S key, $found"
    elif [[ ${AULORA_RELEASE_BUILD:-} = true ]]; then
        echo "$1: a release isn't signed with the owner's key (${owner:-ANDROID_CERT_SHA256 is missing}) but with $found" >&2
        return 1
    else
        echo "Signed with a TEST key, $found. Never distribute it."
    fi
}
