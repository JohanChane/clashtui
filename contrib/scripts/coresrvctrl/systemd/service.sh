#!/bin/sh
# Usage: service.sh --operation OP --scope system|user --service-name SERVICE
set -eu

. "${CLASHTUI_SCRIPT_DIR:-$(dirname "$0")/../..}/lib/clashtui.sh"

check_environment() {
    command -v systemctl >/dev/null 2>&1 || fail 'systemctl is not available'
}

run_systemctl() {
    if [ "$scope" = user ]; then
        if [ "$1" = show ]; then
            LC_ALL=C systemctl --user "$@"
        else
            systemctl --user "$@"
        fi
    elif [ "$1" = show ]; then
        LC_ALL=C systemctl "$@"
    else
        run_privileged systemctl "$@"
    fi
}

query_status() {
    result=0
    properties=$(run_systemctl show --property=LoadState --property=ActiveState -- "$service") || result=$?
    load_state=
    active_state=
    while IFS='=' read -r key value; do
        case "$key" in
            LoadState) load_state=$value ;;
            ActiveState) active_state=$value ;;
        esac
    done <<EOF_PROPERTIES
$properties
EOF_PROPERTIES

    if [ "$load_state" = not-found ]; then
        state=missing
        return
    fi
    [ "$result" -eq 0 ] || fail "systemctl query failed ($result)"
    [ -n "$load_state" ] || fail 'systemctl returned no LoadState'
    case "$active_state" in
        active|reloading) state=active ;;
        inactive|failed|activating|deactivating|maintenance|refreshing) state=inactive ;;
        *) fail "Unknown systemd state: $active_state" ;;
    esac
}

require_installed() {
    [ "$state" != missing ] || fail "Service is not installed: $service"
}

start_service() {
    query_status
    require_installed
    [ "$state" = active ] || run_systemctl start -- "$service"
}

stop_service() {
    query_status
    if [ "$state" = missing ] || [ "$active_state" = inactive ] || [ "$active_state" = failed ]; then
        return 0
    fi
    run_systemctl stop -- "$service"
}

restart_service() {
    query_status
    require_installed
    run_systemctl restart -- "$service"
}

reload_service() {
    query_status
    require_installed
    [ "$state" = active ] || return 0
    run_systemctl reload -- "$service"
}

print_status() {
    query_status
    printf '%s\n' "$state"
}

enable_autostart() {
    query_status
    require_installed
    run_systemctl enable -- "$service"
}

disable_autostart() {
    query_status
    require_installed
    run_systemctl disable -- "$service"
}

main() {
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
    esac
}

main "$@"
