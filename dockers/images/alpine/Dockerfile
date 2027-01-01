FROM alpine:3.22

RUN apk add --no-cache \
    openrc \
    sudo \
    bash \
    curl \
    ca-certificates

# Configure OpenRC for Docker containers (satisfies `need net` without networking)
RUN printf '\nrc_sys="docker"\nrc_provide="loopback net"\nrc_controller_cgroups="NO"\n' >> /etc/rc.conf

RUN echo "root ALL=(ALL) NOPASSWD: ALL" > /etc/sudoers.d/root

# Create user johan with passwordless sudo and XDG_RUNTIME_DIR support
RUN adduser -D -s /bin/bash johan \
    && echo "johan:123" | chpasswd \
    && addgroup johan wheel \
    && echo "johan ALL=(ALL) NOPASSWD: ALL" > /etc/sudoers.d/johan \
    && mkdir -p /run/user \
    && printf '\nexport XDG_RUNTIME_DIR="/run/user/$(id -u)"\n' >> /home/johan/.bashrc \
    && chown johan:johan /home/johan/.bashrc

COPY images/alpine/entrypoint.sh /entrypoint.sh
RUN chmod +x /entrypoint.sh

ENTRYPOINT ["/entrypoint.sh"]
CMD ["sleep", "infinity"]
