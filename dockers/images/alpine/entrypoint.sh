#!/bin/sh
set -e

if [ ! -f /run/openrc/softlevel ]; then
    mkdir -p /run/openrc
    touch /run/openrc/softlevel
fi

# Prepare XDG_RUNTIME_DIR, user softlevel, and default user runlevel for OpenRC --user testing
johan_uid=$(id -u johan 2>/dev/null || true)
if [ -n "$johan_uid" ]; then
    runtime_dir="/run/user/$johan_uid"
    mkdir -p "$runtime_dir/openrc"
    touch "$runtime_dir/openrc/softlevel"
    chown -R johan:johan "$runtime_dir"
    chmod 700 "$runtime_dir"
    mkdir -p /home/johan/.config/rc/runlevels/default
    chown -R johan:johan /home/johan/.config
fi

for svc in /etc/init.d/*; do
    [ -x "$svc" ] && rc-update add "$(basename "$svc")" default 2>/dev/null || true
done

echo "=== Alpine OpenRC + clashtui Dev Container ==="
echo "Project: /home/johan/workspace/clashtui"
echo "OpenRC ready. Use 'rc-service <name> start' etc."
echo ""

exec "$@"
