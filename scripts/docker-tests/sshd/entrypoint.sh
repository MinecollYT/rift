#!/bin/sh
# Echo service, key-only sshd on 2223 and the main sshd on 22, all children
# of this shell (`docker run --init` reaps orphans). Any one exiting stops
# the container.
socat TCP-LISTEN:7777,bind=127.0.0.1,fork,reuseaddr EXEC:cat &
/usr/sbin/sshd -D -e -p 2223 \
    -o PidFile=/run/sshd-2223.pid \
    -o PasswordAuthentication=no \
    -o PubkeyAcceptedAlgorithms=rsa-sha2-256,ssh-ed25519 &
/usr/sbin/sshd -D -e -p 22 &
wait -n
exit 1
