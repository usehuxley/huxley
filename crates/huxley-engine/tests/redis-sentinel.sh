#!/bin/sh
# Starts Valkey with Sentinel for the Redis Sentinel test (sc-340), in one
# container named NAME (default huxley-test-redis-sentinel) on the host's
# network:
#
# - PORT (default 17101): the master, `hxmaster`; PORT+1: its replica.
#   Both take `default` with the password `hxpw`, and the replica also has
#   the user `hxreplica` (password `hxreplica`), so a step signed in as it
#   works only if it reads from the replica.
# - PORT+2: a Sentinel without a password; PORT+3: one with `hxpw`.
#
#   HUXLEY_TEST_REDIS_SENTINEL_URL=redis://127.0.0.1:PORT+2 cargo test -p huxley-engine --test database_steps redis_sentinel
#
# Stop it with `$ENGINE stop NAME`. ENGINE is docker unless set.
set -eu
port=${1:-17101}
name=${2:-huxley-test-redis-sentinel}
engine=${ENGINE:-docker}
replica=$((port + 1))
open=$((port + 2))
locked=$((port + 3))
"$engine" run -d --rm --name "$name" --network host \
  --entrypoint sh docker.io/valkey/valkey:8.1 -c "
    common='--bind 127.0.0.1 --save \"\" --appendonly no --daemonize yes --requirepass hxpw --masterauth hxpw'
    eval valkey-server --port $port \$common --logfile /tmp/master.log
    eval valkey-server --port $replica \$common --replicaof 127.0.0.1 $port --logfile /tmp/replica.log
    for s in $open $locked; do
      {
        echo \"port \$s\"
        echo 'bind 127.0.0.1'
        echo \"sentinel monitor hxmaster 127.0.0.1 $port 1\"
        echo 'sentinel auth-pass hxmaster hxpw'
        echo 'sentinel down-after-milliseconds hxmaster 2000'
        if [ \$s = $locked ]; then echo 'requirepass hxpw'; fi
      } > /tmp/sentinel-\$s.conf
      valkey-sentinel /tmp/sentinel-\$s.conf --daemonize yes --logfile /tmp/sentinel-\$s.log
    done
    sleep infinity" > /dev/null
for _ in $(seq 1 60); do
  if "$engine" exec "$name" valkey-cli -p "$replica" -a hxpw --no-auth-warning info replication 2> /dev/null | grep -q 'master_link_status:up' \
    && "$engine" exec "$name" valkey-cli -p "$open" sentinel replicas hxmaster 2> /dev/null | grep -q "$replica"; then
    "$engine" exec "$name" valkey-cli -p "$replica" -a hxpw --no-auth-warning ACL SETUSER hxreplica on '>hxreplica' '~*' '&*' +@all > /dev/null
    echo "valkey sentinel on 127.0.0.1:$open and :$locked (master $port, replica $replica)"
    exit 0
  fi
  sleep 1
done
"$engine" logs "$name" >&2 || true
echo "sentinel didn't start" >&2
exit 1
