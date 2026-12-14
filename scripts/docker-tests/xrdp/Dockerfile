# Throwaway RDP test server (xrdp + Xorg) for `scripts/docker-tests.ps1`.
# The self-signed TLS certificate is made at build time; user and password
# are for tests only. The session is a bare xterm. No volumes.
FROM alpine:3.25

RUN apk add --no-cache xrdp xorgxrdp xorg-server xterm font-misc-misc \
        openssl bash \
    && openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
        -subj "/CN=rift-xrdp-test" -keyout /etc/xrdp/key.pem -out /etc/xrdp/cert.pem \
    && chmod 600 /etc/xrdp/key.pem \
    && printf '#!/bin/sh\nexec xterm -geometry 200x60+0+0\n' > /etc/xrdp/startwm.sh \
    && chmod 755 /etc/xrdp/startwm.sh \
    && adduser -D -s /bin/sh rdpuser \
    && echo 'rdpuser:rdp-pass' | chpasswd

COPY entrypoint.sh /etc/xrdp/entrypoint.sh
RUN chmod 755 /etc/xrdp/entrypoint.sh

EXPOSE 3389
ENTRYPOINT ["/etc/xrdp/entrypoint.sh"]
