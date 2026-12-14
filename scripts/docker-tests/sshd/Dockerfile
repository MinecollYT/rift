# Throwaway OpenSSH test server for `scripts/docker-tests.ps1`. Host keys
# are made at build time; users and passwords are for tests only. No
# volumes: the container keeps nothing.
#   port 22:   password + public key, agent and TCP forwarding allowed
#   port 2223: public key only, RSA only as rsa-sha2-256 (no SHA-512)
#   127.0.0.1:7777 inside: TCP echo service (target of -L / -D tests)
FROM alpine:3.25

RUN apk add --no-cache openssh-server openssh-sftp-server openssh-keygen \
        openssh-client-default socat putty \
    && ssh-keygen -A \
    && adduser -D -s /bin/sh tester \
    && echo 'tester:test' | chpasswd \
    && adduser -D -s /bin/sh other \
    && echo 'other:other-pass' | chpasswd \
    && install -d -m 700 -o tester -g tester /home/tester/.ssh \
    && install -m 600 -o tester -g tester /dev/null /home/tester/.ssh/authorized_keys \
    && install -d -m 755 -o root -g root /srv/rootonly \
    && echo 'root file' > /srv/rootonly/owned-by-root.txt

COPY sshd_config entrypoint.sh /etc/ssh/
RUN chmod 644 /etc/ssh/sshd_config && chmod 755 /etc/ssh/entrypoint.sh

EXPOSE 22 2223
ENTRYPOINT ["/etc/ssh/entrypoint.sh"]
