#!/bin/sh
# The state (keys, local audit log) stays in /var/lib/huxley-agent: delete
# it yourself to forget the device. The local audit log is evidence.
set -e
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
fi
