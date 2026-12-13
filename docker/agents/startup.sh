#!/bin/sh
set -eu
umask 077
test -n "$ATOM_BOOTSTRAP_B64"
test -d /data
mkdir -p /run/atom
printf '%s' "$ATOM_BOOTSTRAP_B64" | base64 -d > /run/atom/bootstrap.json
unset ATOM_BOOTSTRAP_B64
chown 10001:10001 /data /run/atom /run/atom/bootstrap.json
chmod 700 /data /run/atom
chmod 600 /run/atom/bootstrap.json
exec setpriv --reuid=10001 --regid=10001 --clear-groups --no-new-privs /usr/local/bin/atom serve
