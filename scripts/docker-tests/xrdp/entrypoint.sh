#!/bin/sh
# Session manager and xrdp in the foreground, both children of this shell.
xrdp-sesman --nodaemon &
xrdp --nodaemon &
wait -n
exit 1
