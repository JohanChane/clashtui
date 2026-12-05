FROM gentoo/portage:latest AS portage
FROM gentoo/stage3:latest

# Install sudo and curl using Gentoo's preconfigured official binhost
RUN --mount=type=bind,from=portage,source=/var/db/repos/gentoo,target=/var/db/repos/gentoo \
    if command -v getuto >/dev/null 2>&1; then getuto; fi \
    && emerge --getbinpkg --noreplace --quiet-build=y \
        app-admin/sudo \
        net-misc/curl \
    && rm -rf /var/cache/binpkgs/* /var/cache/distfiles/*

# Configure OpenRC for Docker containers (satisfies `need net` without netifrc)
RUN printf '\nrc_sys="docker"\nrc_provide="loopback net"\nrc_controller_cgroups="NO"\n' >> /etc/rc.conf

# Allow root and johan to sudo without password
RUN grep -qE '^[@#]includedir[[:space:]]+/etc/sudoers\.d$' /etc/sudoers \
    || echo '@includedir /etc/sudoers.d' >> /etc/sudoers \
    && mkdir -p /etc/sudoers.d \
    && echo "root ALL=(ALL) NOPASSWD: ALL" > /etc/sudoers.d/root \
    && useradd -m -G wheel -s /bin/bash johan \
    && echo "johan:123" | chpasswd \
    && echo "johan ALL=(ALL) NOPASSWD: ALL" > /etc/sudoers.d/johan \
    && chmod 0440 /etc/sudoers.d/root /etc/sudoers.d/johan \
    && printf '\nexport XDG_RUNTIME_DIR="/run/user/$(id -u)"\n' >> /home/johan/.bashrc \
    && chown johan:johan /home/johan/.bashrc

COPY images/gentoo/entrypoint.sh /entrypoint.sh
RUN chmod +x /entrypoint.sh

ENTRYPOINT ["/entrypoint.sh"]
CMD ["sleep", "infinity"]
