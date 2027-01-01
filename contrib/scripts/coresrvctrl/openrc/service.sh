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
        if [ "$operation" != uninstall ] && [ ! -f "$XDG_RUNTIME_DIR/openrc/softlevel" ]; then
            fail "OpenRC user session is not running ($XDG_RUNTIME_DIR/openrc/softlevel missing); enable pam_openrc or /etc/init.d/user.<username> first"
        fi
    fi
}

run_detached() {
    if command -v setsid >/dev/null 2>&1; then
        # Upstream OpenRC `supervise-daemon` backgrounds itself without calling `setsid()` on the
        # supervisor process (only on its child), leaving `supervise-daemon` in `service.sh`'s
        # process group where ClashTui's command runner would terminate it on exit.
        # Wrapping in `sh -c 'setsid "$@"; exit $?'` ensures `setsid` is never a process-group
        # leader (even under `sudo` `use_pty`), so BusyBox/util-linux `setsid` never forks away
        # and propagates `rc-service`'s exact exit status synchronously.
        sh -c 'setsid "$@"; exit $?' _ "$@"
    else
        "$@"
    fi
}

run_service_command() {
    if [ "$scope" = user ]; then
        case "${2:-}" in
            status) LC_ALL=C RC_NOCOLOR=YES rc-service --user "$@" ;;
            start|restart) run_detached rc-service --user "$@" ;;
            *) rc-service --user "$@" ;;
        esac
    else
        case "${2:-}" in
            status) LC_ALL=C RC_NOCOLOR=YES rc-service "$@" ;;
            start|restart)
                if command -v setsid >/dev/null 2>&1; then
                    run_privileged sh -c 'setsid "$@"; exit $?' _ rc-service "$@"
                else
                    run_privileged rc-service "$@"
                fi
                ;;
            *) run_privileged rc-service "$@" ;;
        esac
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

check_service_directories() {
    # Do not infer absence from a service directory we cannot inspect.
    if [ "$scope" = user ]; then
        set -- /etc/user/init.d "${XDG_CONFIG_HOME:-${HOME:?HOME is required}/.config}/rc/init.d"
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

    result=0
    details=$(run_service_command "$service" status 2>&1) || result=$?
    case "$result:$details" in
        0:*'status: started'*) state=active ;;
        3:*'status: stopped'*) state=inactive; stopped=true ;;
        4:*'status: stopping'*|8:*'status: starting'*|16:*'status: inactive'*|32:*'status: crashed'*|64:*'status: unsupervised'*) state=inactive ;;
        *) fail "OpenRC status query failed ($result): $details" ;;
    esac
}

start_service() {
    query_status
    require_installed
    [ "$state" = active ] || run_service_command "$service" start
}

stop_service() {
    query_status
    [ "$stopped" = true ] || run_service_command "$service" stop
}

restart_service() {
    query_status
    require_installed
    run_service_command "$service" restart
}

reload_service() {
    query_status
    require_installed
    [ "$state" = active ] || return 0
    run_service_command "$service" reload
}

remove_default_runlevel() {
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
    run_update_command add "$service" default
}

disable_autostart() {
    query_status
    require_installed
    remove_default_runlevel
}

uninstall_service() {
    if [ "$scope" = user ] && [ ! -f "$XDG_RUNTIME_DIR/openrc/softlevel" ]; then
        rc_dir="${XDG_CONFIG_HOME:-${HOME:?HOME is required}/.config}/rc"
        rm -f -- "$rc_dir/runlevels/default/$service" "$rc_dir/init.d/$service"
        return
    fi
    query_status
    [ "$stopped" = true ] || run_service_command "$service" stop
    remove_default_runlevel
    if [ "$scope" = user ]; then
        rm -f -- "${XDG_CONFIG_HOME:-${HOME:?HOME is required}/.config}/rc/init.d/$service"
    else
        run_privileged rm -f -- "/etc/init.d/$service"
    fi
}

dispatch_service_op "$@"
