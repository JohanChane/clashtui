# Shared POSIX sh helpers for clashtui scripts.
# Source via: . "$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh"

CLASHTUI_AUTH_REQUIRED_EXIT_CODE=77

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

run_privileged() {
    if [ "$(id -u)" -eq 0 ]; then
        "$@"
    elif [ -t 0 ]; then
        sudo -- "$@"
    else
        exec 3>&1
        _ct_rc=0
        _ct_err=$(LC_ALL=C sudo -n -- "$@" 2>&1 >&3 3>&-) || _ct_rc=$?
        exec 3>&-
        if [ "$_ct_rc" -ne 0 ]; then
            case "$_ct_err" in
                *'a password is required'*|*'a terminal is required'*|*'interactive authentication is required'*)
                    exit "$CLASHTUI_AUTH_REQUIRED_EXIT_CODE"
                    ;;
            esac
        fi
        [ -z "$_ct_err" ] || printf '%s\n' "$_ct_err" >&2
        return "$_ct_rc"
    fi
}
