#!/bin/sh
# The network, relay and scan processes' users, then the services. They
# start once /etc/huxley-agent/agent.toml exists (ConditionPathExists).
#
# HUXLEY_AGENT_DISCOVERY_ALLOW="192.168.10.0/24,10.20.0.0/16" (and
# optionally HUXLEY_AGENT_DISCOVERY_EXCLUDE) lets Huxley ask this device to
# scan those networks (ADR-158): `huxley-agent setup --discovery-allow`.
set -e
systemd-sysusers /usr/lib/sysusers.d/huxley-agent.conf || true
if [ -n "${HUXLEY_AGENT_DISCOVERY_ALLOW:-}" ]; then
    /usr/bin/huxley-agent setup --config /etc/huxley-agent/agent.toml \
        --discovery-allow="$HUXLEY_AGENT_DISCOVERY_ALLOW" \
        --discovery-exclude="${HUXLEY_AGENT_DISCOVERY_EXCLUDE:-}" \
        || echo "huxley-agent: HUXLEY_AGENT_DISCOVERY_ALLOW wasn't taken (see above)"
fi
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
    systemctl enable huxley-agent-core.service huxley-agent-net.service huxley-agent-exec.service huxley-agent-relay.service huxley-agent-scan.service || true
    # On upgrade, or when the config is already in place: (re)start.
    if [ -f /etc/huxley-agent/agent.toml ]; then
        systemctl restart huxley-agent-core.service huxley-agent-net.service huxley-agent-exec.service huxley-agent-relay.service huxley-agent-scan.service || true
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
