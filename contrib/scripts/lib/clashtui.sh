# Shared POSIX sh helpers for clashtui scripts.
# Source via: . "$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh"

CLASHTUI_AUTH_REQUIRED_EXIT_CODE=77

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

parse_service_args() {
    [ "$#" -eq 3 ] || fail 'Expected OP SCOPE SERVICE'
    operation=$1
    scope=$2
    service=$3

    case "$operation" in
        start|stop|restart|reload|status|enable-autostart|disable-autostart) ;;
        *) fail "Unknown operation: $operation" ;;
    esac
    case "$scope" in
        system|user) ;;
        *) fail "Unknown scope: $scope" ;;
    esac
    case "$service" in
        ''|-*|*[!a-zA-Z0-9_.@:-]*) fail 'Invalid service name' ;;
    esac
}

run_privileged() {
    if [ "$(id -u)" -eq 0 ]; then
        "$@"
        return
    fi
    command -v sudo >/dev/null 2>&1 || fail 'sudo is not available'
    if [ -t 0 ]; then
        sudo -- "$@"
    else
        {
            _ct_rc=0
            _ct_err=$(LC_ALL=C sudo -n -- "$@" 2>&1 1>&3 3>&-) || _ct_rc=$?
        } 3>&1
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
