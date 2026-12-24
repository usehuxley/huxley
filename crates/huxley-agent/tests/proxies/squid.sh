#!/bin/sh
# Starts Squid for the agent's real-proxy test (sc-300) on 127.0.0.1:PORT
# (default 3128), in a container named NAME (default huxley-test-squid),
# with the host's network so it can reach a gateway on 127.0.0.1. Then:
#
#   HUXLEY_TEST_SQUID=127.0.0.1:PORT cargo test -p huxley-agent --test relay through_a_real_squid_proxy
#
# Stop it with `$ENGINE stop NAME`. ENGINE is docker unless set (CI: podman).
set -eu
port=${1:-3128}
name=${2:-huxley-test-squid}
engine=${ENGINE:-docker}
dir=$(cd "$(dirname "$0")" && pwd)
conf=$(mktemp)
sed "s/^http_port 127.0.0.1:3128$/http_port 127.0.0.1:$port/" "$dir/squid.conf" > "$conf"
chmod 644 "$conf"
"$engine" run -d --rm --name "$name" --network host \
  -v "$conf:/etc/squid/squid.conf:ro" \
  -v "$dir/squid.passwd:/etc/squid/huxley.passwd:ro" \
  docker.io/ubuntu/squid:7.2-26.04 > /dev/null
# Ready once it answers (407 without credentials).
for _ in $(seq 1 60); do
  code=$(curl -s -o /dev/null -w '%{http_code}' -m 2 -x "http://127.0.0.1:$port" http://127.0.0.1:1/ || true)
  if [ "$code" = 407 ]; then
    echo "squid on 127.0.0.1:$port"
    exit 0
  fi
  sleep 1
done
"$engine" logs "$name" >&2 || true
echo "squid didn't start" >&2
exit 1
