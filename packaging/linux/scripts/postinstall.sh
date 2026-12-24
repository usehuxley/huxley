#!/bin/sh
# The network and relay processes' users, then the services. They start once
# /etc/huxley-agent/agent.toml exists (ConditionPathExists).
set -e
systemd-sysusers /usr/lib/sysusers.d/huxley-agent.conf || true
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
    systemctl enable huxley-agent-core.service huxley-agent-net.service huxley-agent-exec.service huxley-agent-relay.service || true
    # On upgrade, or when the config is already in place: (re)start.
    if [ -f /etc/huxley-agent/agent.toml ]; then
        systemctl restart huxley-agent-core.service huxley-agent-net.service huxley-agent-exec.service huxley-agent-relay.service || true
    fi
fi

# A relay's listen port (sc-252). Opened only when asked, with
# HUXLEY_AGENT_RELAY_FIREWALL=1, and only in firewalld or ufw when one is
# running; otherwise say what to open.
relay_port() {
    awk '
        /^[[:space:]]*\[/ { in_relay = ($0 ~ /^[[:space:]]*\[relay\][[:space:]]*$/) }
        in_relay && /^[[:space:]]*listen[[:space:]]*=/ {
            sub(/^[^=]*=[[:space:]]*"/, ""); sub(/".*$/, "")
            n = split($0, parts, ":"); print parts[n]; exit
        }' /etc/huxley-agent/agent.toml 2>/dev/null
}
port="$(relay_port || true)"
case "$port" in
    ''|*[!0-9]*) ;;
    *)
        if [ "${HUXLEY_AGENT_RELAY_FIREWALL:-}" = 1 ] && command -v firewall-cmd >/dev/null 2>&1 \
            && firewall-cmd --state >/dev/null 2>&1; then
            firewall-cmd --permanent --add-port="$port/tcp" >/dev/null && firewall-cmd --reload >/dev/null \
                && echo "huxley-agent: opened TCP $port for the relay in firewalld" || true
        elif [ "${HUXLEY_AGENT_RELAY_FIREWALL:-}" = 1 ] && command -v ufw >/dev/null 2>&1 \
            && ufw status 2>/dev/null | grep -q "Status: active"; then
            ufw allow "$port/tcp" comment "Huxley agent relay" >/dev/null \
                && echo "huxley-agent: opened TCP $port for the relay in ufw" || true
        else
            echo "huxley-agent: this device is a relay on TCP $port. If a host firewall is on, allow it, e.g."
            echo "  firewall-cmd --permanent --add-port=$port/tcp && firewall-cmd --reload"
            echo "  ufw allow $port/tcp"
            echo "or reinstall with HUXLEY_AGENT_RELAY_FIREWALL=1 to have the package do it."
        fi
        ;;
esac
