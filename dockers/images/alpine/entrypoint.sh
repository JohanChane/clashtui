#!/bin/sh
set -e

if [ ! -f /run/openrc/softlevel ]; then
    mkdir -p /run/openrc
    touch /run/openrc/softlevel
fi

# Prepare XDG_RUNTIME_DIR and boot OpenRC user session (when supported) for --user testing
johan_uid=$(id -u johan 2>/dev/null || true)
if [ -n "$johan_uid" ]; then
    runtime_dir="/run/user/$johan_uid"
    mkdir -p "$runtime_dir"
    chown johan:johan "$runtime_dir"
    chmod 700 "$runtime_dir"
    for openrc_user_sh in /usr/libexec/rc/sh/openrc-user.sh /lib/rc/sh/openrc-user.sh; do
        if [ -x "$openrc_user_sh" ]; then
            su - johan -c "XDG_RUNTIME_DIR='$runtime_dir' '$openrc_user_sh' start 3>/dev/null"
            break
        fi
    done
fi

for svc in /etc/init.d/*; do
    [ -x "$svc" ] && rc-update add "$(basename "$svc")" default 2>/dev/null || true
done

echo "=== Alpine OpenRC + clashtui Dev Container ==="
echo "Project: /home/johan/workspace/clashtui"
echo "OpenRC ready. Use 'rc-service <name> start' etc."
echo ""

exec "$@"
