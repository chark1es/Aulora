# shellcheck shell=bash
# Source this for what a package asks a phone for because of calls. Google wants to know the reason
# for each of these, so a package names exactly what it uses: all of the list with calls, and
# nothing of it without them.

# check_asks <what refuses> <anything if it has calls>, with every permission of the package on a
# line of its own as input.
check_asks() {
    local -x LC_ALL=C
    local wanted='' found
    [[ -z $2 ]] || wanted=$(printf 'android.permission.%s\n' CAMERA FOREGROUND_SERVICE \
        FOREGROUND_SERVICE_MEDIA_PLAYBACK FOREGROUND_SERVICE_MEDIA_PROJECTION \
        FOREGROUND_SERVICE_MICROPHONE MODIFY_AUDIO_SETTINGS RECORD_AUDIO)
    # The other names are what calls could ask for, and don't: windows over other apps or over the
    # lock screen, and Android's own calling.
    found=$(grep -E '\.(CAMERA|RECORD_AUDIO|MODIFY_AUDIO_SETTINGS|FOREGROUND_SERVICE.*|CAPTURE_.*|BLUETOOTH.*|.*PHONE.*|.*_CALLS?|USE_FULL_SCREEN_INTENT|SYSTEM_ALERT_WINDOW)$' |
        sort -u) || true
    [[ $found != "$wanted" ]] || return 0
    echo "$1: for calls it asks for ${found:-nothing}" "and should for ${wanted:-nothing}" >&2
    return 1
}
