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
# iproute2, util-linux, openssl (a certificate for the HTTPS hosts) and
# python3, and for SNMP snmpsim (`pip install
# snmpsim cryptography`; set SNMPSIM to its snmpsim-command-responder if
# it isn't on the PATH, and HUXLEY_DISCOVERY_LAB_SNMP_REQUIRED=1 to fail
# without it). CI runs it (ci.yml). The LAN, 10.157.0.0/24 and fd57::/64
# on a bridge in the scanner's namespace:
#
#   10.157.0.1    the scanner (ICMP allowed for its group), and fd57::1
#   10.157.0.10   a web server (python's http.server on 80: "SimpleHTTP",
#                 titled "Directory listing for /")
#   10.157.0.11   a TCP listener on 22
#   10.157.0.12   answers ping and ARP only
#   10.157.0.13   a switch over SNMP v2c and v3 (snmpsim, lab-switch.snmprec)
#   10.157.0.14   the same switch over SNMP v3 only (SHA-256, AES-128)
#   10.157.0.15   an HTTPS server on 443 (self-signed: "LabTLS", "Lab TLS")
#   10.157.0.16   HTTP on 80 redirecting to HTTPS on 8443, which redirects
#                 to /login ("Lab Login"): both followed
#   10.157.0.17   HTTP on 80 redirecting to 10.157.0.200: not followed, so
#                 its own title ("Lab Moved")
#   10.157.0.18   HTTP on 80 redirecting to HTTPS on 10.157.0.15, in the
#                 job's networks: followed, with the URL in the results
#   10.157.0.19   HTTPS on 443 with TLS 1.0 only: no title, but "legacy TLS"
#   10.157.0.21   a title on 80 ("Lab LaserJet") and TLS 1.0 only on 443:
#                 a record for each port (sc-437), the titled one is the
#                 host's best page, and it classifies as a printer
#   fd57::13      the same switch over IPv6 only (no IPv4 address)
#   10.157.0.20   mDNS, SSDP and NetBIOS services (discovery-lab-services.py)
#   10.157.0.200  a web server and the same services, outside the job's
#                 networks
#
# The job covers 10.157.0.0/25 and fd57::/120, so 10.157.0.200 must not be
# found (its multicast answers reach the scanner, and are dropped), and the
# scanner's own addresses aren't hosts. Its SNMP credentials, in order: a wrong
# community, the right one, and the v3 user, so .13 and fd57::13 answer the
# second and .14 the third.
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
    snmpsim=${SNMPSIM:-$(command -v snmpsim-command-responder || true)}
    if [ -z "$snmpsim" ]; then
        [ -n "${HUXLEY_DISCOVERY_LAB_SNMP_REQUIRED:-}" ] && { echo "no snmpsim"; exit 1; }
        echo "== no snmpsim: the lab runs without SNMP"
    fi
    export SNMPSIM_BIN=$snmpsim
    exec unshare --user --map-root-user --net --fork "$0" --inside "$binary"
fi

binary="$2"
net=10.157.0
net6=fd57:
children=()
trap 'kill "${children[@]}" 2>/dev/null || true' EXIT

ip link set lo up
ip link add br0 type bridge mcast_snooping 0
ip addr add "$net.1/24" dev br0
ip addr add "$net6:1/64" dev br0 nodad
ip link set br0 up
# Group 0 is the only one mapped in this user namespace: the scanner's.
sysctl -qw net.ipv4.ping_group_range="0 0"

# A host: a namespace of its own (kept by a sleeping process), on the
# bridge. Prints the process id to run things in it with nsenter.
host() { # name last-octet (or none: IPv6 only)
    unshare --net sleep infinity &
    local pid=$!
    children+=("$pid")
    sleep 0.2
    ip link add "p-$1" type veth peer name "v-$1"
    ip link set "v-$1" netns "$pid"
    ip link set "p-$1" master br0 up
    [ "$2" = none ] || nsenter -t "$pid" -n ip addr add "$net.$2/24" dev "v-$1"
    nsenter -t "$pid" -n ip link set "v-$1" up
    nsenter -t "$pid" -n ip link set lo up
    pids[$1]=$pid
}
# An IPv6 address for a host, on the same bridge.
host6() { # name last-group
    nsenter -t "${pids[$1]}" -n ip addr add "$net6:$2/64" dev "v-$1" nodad
}
declare -A pids
host web 10
host ssh 11
host ping 12
host svc 20
host tls 15
host redir 16
host away 17
host via 18
host legacy 19
host both 21
host outside 200
snmp_expect=""
if [ -n "${SNMPSIM_BIN:-}" ]; then
    host snmp 13
    host snmp3 14
    # The same switch over IPv6 only, in a namespace with no IPv4 address,
    # so only the IPv6 sweep can find it.
    host snmp6 none
    host6 snmp6 13
    data=$(mktemp -d)
    cp scripts/discovery-lab/lab-switch.snmprec "$data/"
    v3=(--v3-user=huxley --v3-auth-key=lab-auth-key --v3-auth-proto=SHA256
        --v3-priv-key=lab-priv-key --v3-priv-proto=AES128)
    # snmpsim insists on dropping root to a user it names, and a user
    # namespace can't setgroups(): it stays the namespace's root (the
    # invoking user outside it), with setgroups() a no-op.
    python=$(head -1 "$SNMPSIM_BIN" | sed 's/^#! *//')
    snmpsim() {
        nsenter -t "$1" -n "$python" -c 'import os, sys
os.setgroups = lambda groups: None
from snmpsim.commands.responder import main
sys.argv[0] = "snmpsim-command-responder"
sys.exit(main())' --data-dir="$data" --cache-dir="$data" "${v3[@]}" \
            --process-user=root --process-group=root --logging-method=null "${@:2}" &
        children+=("$!")
    }
    snmpsim "${pids[snmp]}" --agent-udpv4-endpoint=10.157.0.13:161
    snmpsim "${pids[snmp6]}" "--agent-udpv6-endpoint=[$net6:13]:161"
    snmpsim "${pids[snmp3]}" --agent-udpv4-endpoint=10.157.0.14:161 --v3-only
    export HUXLEY_DISCOVERY_LAB_SNMP='[
      ["snmp-1", {"version": "v2c", "community": "not-this-one"}],
      ["snmp-2", {"version": "v2c", "community": "lab-switch"}],
      ["snmp-3", {"version": "v3", "user": "huxley", "level": "authPriv",
                  "authProtocol": "sha256", "authKey": "lab-auth-key",
                  "privProtocol": "aes128", "privKey": "lab-priv-key", "context": "lab-switch"}]]'
    snmp_expect=",$net.13~lab-switch,$net.13@snmp-2,$net.14~lab-switch,$net.14@snmp-3"
    snmp_expect+=",[$net6:13]~lab-switch,[$net6:13]@snmp-2"
fi

empty=$(mktemp -d)
for h in web outside; do
    nsenter -t "${pids[$h]}" -n python3 -m http.server 80 --bind 0.0.0.0 --directory "$empty" >/dev/null 2>&1 &
    children+=("$!")
done
cert=$(mktemp)
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 2 \
    -subj /CN=lab-device -keyout "$cert" -out "$cert" 2>/dev/null
web() { # host port cert-or-plain server route...
    nsenter -t "${pids[$1]}" -n python3 scripts/discovery-lab-web.py "$net.${2%%:*}" "${2#*:}" "${@:3}" &
    children+=("$!")
}
web tls 15:443 "$cert" LabTLS "/=Lab TLS"
web redir 16:80 plain LabRedirect "/>https://$net.16:8443/"
web redir 16:8443 "$cert" LabLogin "/>login" "/login=Lab Login"
web away 17:80 plain LabAway "/>http://$net.200/"
web via 18:80 plain LabVia "/>https://$net.15/"
web legacy 19:443 "tls1.0:$cert" LabLegacy "/=Lab Legacy"
web both 21:80 plain LabBoth "/=Lab LaserJet"
web both 21:443 "tls1.0:$cert" LabBothOld "/=Lab Old"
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
# snmpsim takes a moment to load its data.
sleep 3

echo "== scanning $net.0/25 and $net6:/120 from $net.1 and $net6:1"
HUXLEY_DISCOVERY_LAB_NETS="$net.0/25,$net6:/120" \
HUXLEY_DISCOVERY_LAB_EXPECT="$net.10:80,$net.10=SimpleHTTP,$net.10^Directory listing for /,$net.10/mac,$net.11:22,$net.11/mac,$net.12,$net.12/mac,$net.15:443,$net.15=LabTLS,$net.15^Lab TLS,$net.16^Lab Login,$net.16=LabLogin,$net.17^Lab Moved,$net.18^Lab TLS,$net.18+url=https://$net.15/,$net.19:443,$net.19+tls=legacy,$net.21^Lab LaserJet,$net.21+tls=legacy@443,$net.21*80,$net.21#printer,$net.20+mdns=_ipp._tcp,$net.20+ssdp=Lab,$net.20+netbios=LABPC,!$net.200,!$net.1,![$net6:1]$snmp_expect" \
    "$binary" scan::tests::lab --ignored --exact --nocapture --test-threads=1
rmdir "$empty"
rm -f "$cert"
[ -n "${data:-}" ] && rm -rf "$data"
echo "== the lab passed"
