#!/bin/sh
# Two vsftpd instances, one per TLS mode, both children of this shell.
# vsftpd must not be PID 1: its listener crashed (SIGSEGV) when it reaped
# the other instance's processes. `docker run --init` reaps orphans.
vsftpd /etc/vsftpd/vsftpd-implicit.conf &
vsftpd /etc/vsftpd/vsftpd-explicit.conf &
# Either one exiting stops the container.
wait -n
exit 1
