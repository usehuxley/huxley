#!/bin/sh
# Starts a Valkey cluster for the Redis Cluster test (sc-331, sc-340):
# three masters on 127.0.0.1:PORT, PORT+1 and PORT+2 (default 17001) and
# a replica of each on PORT+3 to PORT+5, no password for `default`, in one
# container named NAME (default huxley-test-redis-cluster) on the host's
# network, so the nodes announce 127.0.0.1. Every node also has the ACL
# user `hxmoved` (password `hxmoved`) that may not run CLUSTER, so the test
# can check redirects work without the slot map; and the replicas only
# have the user `hxreplica` (password `hxreplica`), so a step signed in as
# it works only if it reads from a replica. Then:
#
#   HUXLEY_TEST_REDIS_CLUSTER_URL=redis://127.0.0.1:PORT cargo test -p huxley-engine --test database_steps redis_cluster
#
# Stop it with `$ENGINE stop NAME`. ENGINE is docker unless set.
set -eu
port=${1:-17001}
name=${2:-huxley-test-redis-cluster}
engine=${ENGINE:-docker}
ports="$port $((port + 1)) $((port + 2)) $((port + 3)) $((port + 4)) $((port + 5))"
"$engine" run -d --rm --name "$name" --network host \
  --entrypoint sh docker.io/valkey/valkey:8.1 -c "
    for p in $ports; do
      mkdir -p /data/\$p && cd /data/\$p
      valkey-server --port \$p --bind 127.0.0.1 --cluster-enabled yes \
        --cluster-config-file nodes.conf --save '' --appendonly no \
        --daemonize yes --logfile /data/\$p/log
    done
    sleep infinity" > /dev/null
for _ in $(seq 1 60); do
  if "$engine" exec "$name" valkey-cli -p $((port + 5)) ping 2> /dev/null | grep -q PONG; then
    break
  fi
  sleep 1
done
nodes=""
for p in $ports; do nodes="$nodes 127.0.0.1:$p"; done
# shellcheck disable=SC2086 # one address per word
"$engine" exec "$name" valkey-cli --cluster create $nodes \
  --cluster-replicas 1 --cluster-yes > /dev/null
for p in $ports; do
  "$engine" exec "$name" valkey-cli -p "$p" ACL SETUSER hxmoved on '>hxmoved' '~*' '&*' +@all -cluster > /dev/null
done
for _ in $(seq 1 60); do
  replicas=0
  for p in $ports; do
    if "$engine" exec "$name" valkey-cli -p "$p" role 2> /dev/null | head -1 | grep -q slave; then
      replicas=$((replicas + 1))
    fi
  done
  if [ "$replicas" = 3 ] && "$engine" exec "$name" valkey-cli -p "$port" cluster info | grep -q 'cluster_state:ok'; then
    for p in $ports; do
      if "$engine" exec "$name" valkey-cli -p "$p" role | head -1 | grep -q slave; then
        "$engine" exec "$name" valkey-cli -p "$p" ACL SETUSER hxreplica on '>hxreplica' '~*' '&*' +@all > /dev/null
      fi
    done
    echo "valkey cluster on 127.0.0.1:$port-$((port + 5))"
    exit 0
  fi
  sleep 1
done
"$engine" logs "$name" >&2 || true
echo "the cluster didn't start" >&2
exit 1
