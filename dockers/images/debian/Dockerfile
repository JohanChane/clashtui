FROM debian:trixie

# Avoid interactive prompts during package install
ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update && apt-get install -y --no-install-recommends \
    systemd \
    systemd-sysv \
    dbus \
    dbus-user-session \
    libpam-systemd \
    sudo \
    bash \
    curl \
    ca-certificates \
    && apt-get clean \
    && rm -rf /var/lib/apt/lists/*

# Allow root to sudo without password
RUN echo "root ALL=(ALL) NOPASSWD: ALL" > /etc/sudoers.d/root

# Create user johan with passwordless sudo and lingering user-systemd support
RUN useradd -m -s /bin/bash johan \
    && echo "johan:123" | chpasswd \
    && usermod -aG sudo johan \
    && echo "johan ALL=(ALL) NOPASSWD: ALL" > /etc/sudoers.d/johan \
    && mkdir -p /var/lib/systemd/linger \
    && touch /var/lib/systemd/linger/johan \
    && printf '\nexport XDG_RUNTIME_DIR="/run/user/$(id -u)"\nexport DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"\n' >> /home/johan/.bashrc \
    && chown johan:johan /home/johan/.bashrc

# Mask irrelevant systemd units that would fail in a container
RUN systemctl mask \
    dev-ttyS*.device \
    getty.target \
    getty@.service \
    console-getty.service \
    systemd-udevd.service \
    systemd-udevd-kernel.socket \
    systemd-udevd-control.socket \
    systemd-modules-load.service \
    systemd-ask-password-console.path \
    systemd-ask-password-wall.path \
    systemd-random-seed.service \
    systemd-update-utmp.service \
    systemd-resolved.service \
    ; :

COPY images/debian/entrypoint.sh /entrypoint.sh
RUN chmod +x /entrypoint.sh

# Writable machine-id for systemd
RUN : > /etc/machine-id

ENTRYPOINT ["/entrypoint.sh"]
CMD ["/sbin/init"]
