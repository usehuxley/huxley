#!/usr/bin/env bash
# The network discovery lab (ADR-158): the agent's scanner, sandboxed as it
# is in the scan process (seccomp and Landlock), against a small LAN of
# network namespaces.
#
#   scripts/discovery-lab.sh
#
# Linux only, and rootless: it runs in a user namespace of its own, so it
# needs unprivileged user namespaces (on Ubuntu 24.04 and later, first
# `sudo sysctl kernel.apparmor_restrict_unprivileged_userns=0`), plus
# iproute2, util-linux and python3. CI runs it (agent.yml). The LAN,
# 10.157.0.0/24 on a bridge in the scanner's namespace:
#
#   10.157.0.1    the scanner (ICMP allowed for its group)
#   10.157.0.10   a web server (python's http.server on 80: "SimpleHTTP")
#   10.157.0.11   a TCP listener on 22
#   10.157.0.12   answers ping and ARP only
#   10.157.0.20   mDNS, SSDP and NetBIOS services (discovery-lab-services.py)
#   10.157.0.200  a web server and the same services, outside the job's
#                 networks
#
# The job covers 10.157.0.0/25, so 10.157.0.200 must not be found (its
# multicast answers reach the scanner, and are dropped), and the scanner's
# own address isn't a host.
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "${1:-}" != --inside ]; then
    echo "== building the scanner's test binary"
    binary=$(cargo test -p huxley-agent --lib --no-run --message-format=json \
        | python3 -c 'import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m["target"]["name"] == "huxley_agent" and m.get("executable") and m["profile"]["test"]:
        print(m["executable"])' | tail -1)
    [ -x "$binary" ] || { echo "no test binary"; exit 1; }
    exec unshare --user --map-root-user --net --fork "$0" --inside "$binary"
fi

binary="$2"
net=10.157.0
children=()
trap 'kill "${children[@]}" 2>/dev/null || true' EXIT

ip link set lo up
ip link add br0 type bridge mcast_snooping 0
ip addr add "$net.1/24" dev br0
ip link set br0 up
# Group 0 is the only one mapped in this user namespace: the scanner's.
sysctl -qw net.ipv4.ping_group_range="0 0"

# A host: a namespace of its own (kept by a sleeping process), on the
# bridge. Prints the process id to run things in it with nsenter.
host() { # name last-octet
    unshare --net sleep infinity &
    local pid=$!
    children+=("$pid")
    sleep 0.2
    ip link add "p-$1" type veth peer name "v-$1"
    ip link set "v-$1" netns "$pid"
    ip link set "p-$1" master br0 up
    nsenter -t "$pid" -n ip addr add "$net.$2/24" dev "v-$1"
    nsenter -t "$pid" -n ip link set "v-$1" up
    nsenter -t "$pid" -n ip link set lo up
    pids[$1]=$pid
}
declare -A pids
host web 10
host ssh 11
host ping 12
host svc 20
host outside 200

empty=$(mktemp -d)
for h in web outside; do
    nsenter -t "${pids[$h]}" -n python3 -m http.server 80 --bind 0.0.0.0 --directory "$empty" >/dev/null 2>&1 &
    children+=("$!")
done
nsenter -t "${pids[ssh]}" -n python3 -c '
import socket
s = socket.socket()
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("0.0.0.0", 22))
s.listen()
while True:
    c, _ = s.accept()
    c.close()' >/dev/null 2>&1 &
children+=("$!")
for h in svc:20:LABPC:Lab outside:200:FARPC:Far; do
    IFS=: read -r name octet nb friendly <<<"$h"
    nsenter -t "${pids[$name]}" -n python3 scripts/discovery-lab-services.py "$net.$octet" "$nb" "$friendly" &
    children+=("$!")
done
sleep 1

echo "== scanning $net.0/25 from $net.1"
HUXLEY_DISCOVERY_LAB_NETS="$net.0/25" \
HUXLEY_DISCOVERY_LAB_EXPECT="$net.10:80,$net.10=SimpleHTTP,$net.10/mac,$net.11:22,$net.11/mac,$net.12,$net.12/mac,$net.20+mdns=_ipp._tcp,$net.20+ssdp=Lab,$net.20+netbios=LABPC,!$net.200,!$net.1" \
    "$binary" scan::tests::lab --ignored --exact --nocapture --test-threads=1
rmdir "$empty"
echo "== the lab passed"
