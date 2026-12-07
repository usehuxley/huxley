#!/bin/sh
# The network process's user, then the services. They start once
# /etc/huxley-agent/agent.toml exists (ConditionPathExists).
set -e
systemd-sysusers /usr/lib/sysusers.d/huxley-agent.conf || true
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
    systemctl enable huxley-agent-core.service huxley-agent-net.service huxley-agent-exec.service || true
    # On upgrade, or when the config is already in place: (re)start.
    if [ -f /etc/huxley-agent/agent.toml ]; then
        systemctl restart huxley-agent-core.service huxley-agent-net.service huxley-agent-exec.service || true
    fi
fi
