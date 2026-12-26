#!/bin/sh
# Starts a three-node Valkey cluster (no replicas, no password for
# `default`) for the Redis Cluster test (sc-331) on 127.0.0.1:PORT,
# PORT+1 and PORT+2 (default 17001), in one container named NAME (default
# huxley-test-redis-cluster) on the host's network, so the nodes announce
# 127.0.0.1. Every node also has the ACL user `hxmoved` (password
# `hxmoved`) that may not run CLUSTER, so the test can check redirects
# work without the slot map. Then:
#
#   HUXLEY_TEST_REDIS_CLUSTER_URL=redis://127.0.0.1:PORT cargo test -p huxley-engine --test database_steps redis_cluster
#
# Stop it with `$ENGINE stop NAME`. ENGINE is docker unless set.
set -eu
port=${1:-17001}
name=${2:-huxley-test-redis-cluster}
engine=${ENGINE:-docker}
"$engine" run -d --rm --name "$name" --network host \
  --entrypoint sh docker.io/valkey/valkey:8.1 -c "
    for p in $port $((port + 1)) $((port + 2)); do
      mkdir -p /data/\$p && cd /data/\$p
      valkey-server --port \$p --bind 127.0.0.1 --cluster-enabled yes \
        --cluster-config-file nodes.conf --save '' --appendonly no \
        --daemonize yes --logfile /data/\$p/log
    done
    sleep infinity" > /dev/null
for _ in $(seq 1 60); do
  if "$engine" exec "$name" valkey-cli -p $((port + 2)) ping 2> /dev/null | grep -q PONG; then
    break
  fi
  sleep 1
done
"$engine" exec "$name" valkey-cli --cluster create \
  127.0.0.1:$port 127.0.0.1:$((port + 1)) 127.0.0.1:$((port + 2)) \
  --cluster-replicas 0 --cluster-yes > /dev/null
for p in $port $((port + 1)) $((port + 2)); do
  "$engine" exec "$name" valkey-cli -p "$p" ACL SETUSER hxmoved on '>hxmoved' '~*' '&*' +@all -cluster > /dev/null
done
for _ in $(seq 1 60); do
  if "$engine" exec "$name" valkey-cli -p "$port" cluster info | grep -q 'cluster_state:ok'; then
    echo "valkey cluster on 127.0.0.1:$port-$((port + 2))"
    exit 0
  fi
  sleep 1
done
"$engine" logs "$name" >&2 || true
echo "the cluster didn't start" >&2
exit 1
