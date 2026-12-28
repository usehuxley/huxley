#!/bin/sh
# Stop the services on removal (not on upgrade: the new version restarts them).
set -e
case "$1" in
    remove|purge|0)
        if [ -d /run/systemd/system ]; then
            systemctl disable --now huxley-agent-scan.service huxley-agent-relay.service huxley-agent-exec.service huxley-agent-net.service huxley-agent-core.service || true
        fi
        ;;
esac
