#!/bin/sh
# Usage: service.sh --operation OP --scope system|user --service-name SERVICE
set -eu

. "${CLASHTUI_SCRIPT_DIR:-$(dirname "$0")/../..}/lib/clashtui.sh"

check_environment() {
    command -v rc-service >/dev/null 2>&1 || fail 'rc-service is not available'
    if [ "$scope" = user ]; then
        [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -d "$XDG_RUNTIME_DIR" ] && [ -x "$XDG_RUNTIME_DIR" ] || fail 'OpenRC user services require an accessible XDG_RUNTIME_DIR'
        help=$(LC_ALL=C rc-service --help 2>&1) || fail 'Cannot inspect rc-service capabilities'
        case "$help" in
            *--user*) ;;
            *) fail 'This OpenRC version does not support user services' ;;
        esac
    fi
}

run_service_command() {
    if [ "$scope" = user ]; then
        if [ "${2:-}" = status ]; then
            LC_ALL=C RC_NOCOLOR=YES rc-service --user "$@"
        else
            rc-service --user "$@"
        fi
    elif [ "${2:-}" = status ]; then
        LC_ALL=C RC_NOCOLOR=YES rc-service "$@"
    else
        run_privileged rc-service "$@"
    fi
}

run_update_command() {
    command -v rc-update >/dev/null 2>&1 || fail 'rc-update is not available'
    if [ "$scope" = user ]; then
        if [ "$1" = show ]; then
            LC_ALL=C RC_NOCOLOR=YES rc-update --user "$@"
        else
            rc-update --user "$@"
        fi
    elif [ "$1" = show ]; then
        LC_ALL=C RC_NOCOLOR=YES rc-update "$@"
    else
        run_privileged rc-update "$@"
    fi
}

user_rc_dir() {
    printf '%s/rc' "${XDG_CONFIG_HOME:-${HOME:?HOME is required}/.config}"
}

ensure_user_softlevel() {
    [ "$scope" = user ] || return 0
    [ -f "$XDG_RUNTIME_DIR/openrc/softlevel" ] && return 0
    mkdir -p -- "$XDG_RUNTIME_DIR/openrc" || fail "Cannot initialize OpenRC user runtime directory: $XDG_RUNTIME_DIR/openrc"
    : > "$XDG_RUNTIME_DIR/openrc/softlevel" || fail "Cannot initialize OpenRC user softlevel: $XDG_RUNTIME_DIR/openrc/softlevel"
}

ensure_user_default_runlevel() {
    [ "$scope" = user ] || return 0
    default_dir="$(user_rc_dir)/runlevels/default"
    [ -d "$default_dir" ] && return 0
    mkdir -p -- "$default_dir" || fail "Cannot create OpenRC user runlevel directory: $default_dir"
}

check_service_directories() {
    # Do not infer absence from a service directory we cannot inspect.
    if [ "$scope" = user ]; then
        set -- /etc/user/init.d "$(user_rc_dir)/init.d"
    else
        set -- /etc/init.d /usr/local/etc/init.d
    fi
    for directory do
        [ ! -d "$directory" ] || { [ -r "$directory" ] && [ -x "$directory" ]; } || fail "Cannot inspect $directory"
    done
}

query_status() {
    stopped=false
    result=0
    # Redirect the external command only, so shell xtrace is not mistaken for
    # an existence-query diagnostic when rc-service returns an empty exit 1.
    if [ "$scope" = user ]; then
        set -- rc-service --user
    else
        set -- rc-service
    fi
    details=$(LC_ALL=C RC_NOCOLOR=YES "$@" --exists "$service" 2>&1) || result=$?
    if [ "$result" -ne 0 ]; then
        [ "$result" -eq 1 ] && [ -z "$details" ] || fail "OpenRC existence query failed: $details"
        check_service_directories
        state=missing
        stopped=true
        return
    fi
    if [ "$scope" = user ] && [ ! -f "$XDG_RUNTIME_DIR/openrc/softlevel" ]; then
        state=inactive
        stopped=true
        return
    fi

    result=0
    details=$(run_service_command "$service" status 2>&1) || result=$?
    case "$result:$details" in
        0:*'status: started'*) state=active ;;
        3:*'status: stopped'*) state=inactive; stopped=true ;;
        4:*'status: stopping'*|8:*'status: starting'*|16:*'status: inactive'*|32:*'status: crashed'*) state=inactive ;;
        *) fail "OpenRC status query failed ($result): $details" ;;
    esac
}

start_service() {
    query_status
    require_installed
    if [ "$state" != active ]; then
        ensure_user_softlevel
        run_service_command "$service" start
    fi
}

stop_service() {
    query_status
    [ "$stopped" = true ] || run_service_command "$service" stop
}

restart_service() {
    query_status
    require_installed
    ensure_user_softlevel
    run_service_command "$service" restart
}

reload_service() {
    query_status
    require_installed
    [ "$state" = active ] || return 0
    run_service_command "$service" reload
}

remove_default_runlevel() {
    if [ "$scope" = user ] && [ ! -d "$(user_rc_dir)/runlevels/default" ]; then
        return 0
    fi
    # Deleting an absent membership is an error in rc-update itself.
    membership=$(run_update_command show default) || fail 'Cannot query OpenRC runlevel membership'
    enabled=false
    while read -r name separator runlevel; do
        if [ "$name" = "$service" ] && [ "$separator" = '|' ] && [ "$runlevel" = default ]; then
            enabled=true
        fi
    done <<EOF_MEMBERSHIP
$membership
EOF_MEMBERSHIP
    [ "$enabled" = false ] || run_update_command del "$service" default
}

enable_autostart() {
    query_status
    require_installed
    ensure_user_default_runlevel
    run_update_command add "$service" default
}

disable_autostart() {
    query_status
    require_installed
    remove_default_runlevel
}

uninstall_service() {
    query_status
    [ "$stopped" = true ] || run_service_command "$service" stop
    remove_default_runlevel
    if [ "$scope" = user ]; then
        rm -f -- "$(user_rc_dir)/init.d/$service"
    else
        run_privileged rm -f -- "/etc/init.d/$service"
    fi
}

dispatch_service_op "$@"
