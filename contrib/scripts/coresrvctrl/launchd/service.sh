#!/bin/sh
# Usage: service.sh --operation OP --scope system|user --service-name SERVICE
set -eu

. "${CLASHTUI_SCRIPT_DIR:-$(dirname "$0")/../..}/lib/clashtui.sh"

check_environment() {
    command -v launchctl >/dev/null 2>&1 || fail 'launchctl is not available'
    if [ "$scope" = system ]; then
        domain=system
        directory=/Library/LaunchDaemons
    else
        domain="gui/$(id -u)"
        directory="${HOME:?HOME is required}/Library/LaunchAgents"
    fi
    target=$domain/$service
    plist=$directory/$service.plist
}

run_launchctl() {
    # Read-only queries do not require system privileges or a sudo timestamp.
    if [ "$1" = print ]; then
        LC_ALL=C launchctl "$@"
    elif [ "$scope" = user ]; then
        launchctl "$@"
    else
        run_privileged launchctl "$@"
    fi
}

inspect_plist() {
    # Unreadable paths are query failures, not evidence that a service is absent.
    probe=$directory
    # Check the nearest existing ancestor before treating an absent path as missing.
    while [ ! -e "$probe" ] && [ ! -L "$probe" ]; do
        parent=${probe%/*}
        [ "$parent" != "$probe" ] || fail "Cannot inspect $directory"
        probe=${parent:-/}
    done
    [ -d "$probe" ] && [ -r "$probe" ] && [ -x "$probe" ] || fail "Cannot inspect $directory"
    if [ -f "$plist" ]; then
        [ -r "$plist" ] || fail "Cannot read $plist"
        printf 'inactive\n'
    else
        printf 'missing\n'
    fi
}

query_status() {
    loaded=false
    if details=$(run_launchctl print "$target" 2>&1); then
        loaded=true
        case "$details" in
            *'state = running'*) state=active ;;
            *'state = '*) state=inactive ;;
            *) fail 'Unrecognized launchctl print output' ;;
        esac
        return
    fi
    # A failed query is not evidence of absence until its domain is accessible
    # and launchctl explicitly identifies the service as absent.
    case "$details" in
        *'Could not find service'*|*'Could not find specified service'*) ;;
        *) fail "$details" ;;
    esac
    run_launchctl print "$domain" >/dev/null || fail "Cannot query launchd domain: $domain"
    state=$(inspect_plist) || fail "Cannot inspect $plist"
}

unload_service() {
    run_launchctl bootout "$target" || fail "Could not bootout $target"
    query_status
    attempts=0
    while [ "$loaded" = true ] && [ "$attempts" -lt 5 ]; do
        sleep 1
        attempts=$((attempts + 1))
        query_status
    done
    [ "$loaded" = false ] || fail 'launchctl bootout left the service loaded'
}

load_service() {
    file_state=$(inspect_plist) || fail "Cannot inspect $plist"
    [ "$file_state" = inactive ] || fail "Cannot read $plist"
    # Force this manual load without changing the persistent autostart override.
    run_launchctl load -F "$plist" || fail 'launchctl load failed'
    query_status
    attempts=0
    while [ "$loaded" = true ] && [ "$state" != active ] && [ "$attempts" -lt 5 ]; do
        sleep 1
        attempts=$((attempts + 1))
        query_status
    done
    [ "$state" = active ] || fail 'Service did not start; check its plist and core config'
}

start_service() {
    query_status
    require_installed
    if [ "$state" = active ]; then
        return 0
    fi
    [ "$loaded" = false ] || unload_service
    load_service
}

stop_service() {
    query_status
    [ "$loaded" = false ] || unload_service
}

restart_service() {
    query_status
    require_installed
    [ "$loaded" = false ] || unload_service
    load_service
}

reload_service() {
    query_status
    require_installed
    [ "$state" = active ] || return 0
    run_launchctl kill SIGHUP "$target"
}

enable_autostart() {
    query_status
    require_installed
    run_launchctl enable "$target"
}

disable_autostart() {
    query_status
    require_installed
    run_launchctl disable "$target"
}

uninstall_service() {
    query_status
    [ "$loaded" = false ] || unload_service
    if [ -e "$plist" ] || [ -L "$plist" ]; then
        if [ "$scope" = user ]; then
            rm -f -- "$plist"
        else
            run_privileged rm -f -- "$plist"
        fi
    fi
}

dispatch_service_op "$@"
