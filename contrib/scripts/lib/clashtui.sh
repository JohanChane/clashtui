# Shared POSIX sh helpers for clashtui scripts.
# Source via: . "$CLASHTUI_SCRIPT_DIR/lib/clashtui.sh"

CLASHTUI_AUTH_REQUIRED_EXIT_CODE=77

for _ct_sbin in /usr/local/sbin /usr/sbin /sbin; do
    case ":${PATH:-}:" in
        *":$_ct_sbin:"*) ;;
        *) [ -d "$_ct_sbin" ] && PATH="${PATH:+$PATH:}$_ct_sbin" ;;
    esac
done
unset _ct_sbin
export PATH

fail() {
    printf '%s\n' "$*" >&2
    exit 1
}

# Validate that an option token ($1) is followed by a non-empty value argument.
# Usage: require_opt_value "$1" "$#" "${2-}"
require_opt_value() {
    [ "$2" -ge 2 ] && [ -n "$3" ] || fail "Missing value for $1"
}

# Validate that an --option=value token ($1) extracted a non-empty value ($2).
# Usage: val=${1#*=}; require_opt_eq_value "$1" "$val"
require_opt_eq_value() {
    [ -n "$2" ] || fail "Missing value for ${1%%=*}"
}

parse_service_args() {
    operation=
    scope=
    service=
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --operation)
                require_opt_value "$1" "$#" "${2-}"
                operation=$2
                shift 2
                ;;
            --operation=*)
                operation=${1#*=}
                require_opt_eq_value "$1" "$operation"
                shift
                ;;
            --scope)
                require_opt_value "$1" "$#" "${2-}"
                scope=$2
                shift 2
                ;;
            --scope=*)
                scope=${1#*=}
                require_opt_eq_value "$1" "$scope"
                shift
                ;;
            --service-name)
                require_opt_value "$1" "$#" "${2-}"
                service=$2
                shift 2
                ;;
            --service-name=*)
                service=${1#*=}
                require_opt_eq_value "$1" "$service"
                shift
                ;;
            *)
                fail "Unknown argument: $1"
                ;;
        esac
    done

    [ -n "$operation" ] || fail 'Missing required option: --operation'
    [ -n "$scope" ] || fail 'Missing required option: --scope'
    [ -n "$service" ] || fail 'Missing required option: --service-name'

    case "$operation" in
        start|stop|restart|reload|status|enable-autostart|disable-autostart|uninstall) ;;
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

parse_open_args() {
    target_path=
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --path)
                require_opt_value "$1" "$#" "${2-}"
                target_path=$2
                shift 2
                ;;
            --path=*)
                target_path=${1#*=}
                require_opt_eq_value "$1" "$target_path"
                shift
                ;;
            *)
                fail "Unknown argument: $1"
                ;;
        esac
    done

    [ -n "$target_path" ] || fail 'Missing required option: --path'
    case "$target_path" in
        /*) ;;
        *) fail 'open.sh: --path must be absolute' ;;
    esac
}

parse_copy_args() {
    backend=auto
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --backend)
                require_opt_value "$1" "$#" "${2-}"
                backend=$2
                shift 2
                ;;
            --backend=*)
                backend=${1#*=}
                require_opt_eq_value "$1" "$backend"
                shift
                ;;
            *)
                fail "Unknown argument: $1"
                ;;
        esac
    done

    case "$backend" in
        auto|osc52|pbcopy|wl-copy|xclip|xsel) ;;
        *) fail "Unknown clipboard backend: $backend" ;;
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

require_installed() {
    [ "$state" != missing ] || fail "Service is not installed: $service"
}

print_status() {
    query_status
    printf '%s\n' "$state"
}

dispatch_service_op() {
    parse_service_args "$@"
    check_environment

    case "$operation" in
        start) start_service ;;
        stop) stop_service ;;
        restart) restart_service ;;
        reload) reload_service ;;
        status) print_status ;;
        enable-autostart) enable_autostart ;;
        disable-autostart) disable_autostart ;;
        uninstall) uninstall_service ;;
    esac
}
