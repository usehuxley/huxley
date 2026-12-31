#!/usr/bin/env bash
# Installs Huxley with the units in this folder inside a throwaway container
# that boots systemd as PID 1, the way docs/systemd.md says, and checks it:
#
#   - systemd-sysusers and systemd-tmpfiles make the user and folders;
#   - PostgreSQL in the same container; huxley.service and
#     huxley-frontend@web.service (and @portal, if built) come up as `huxley`;
#   - /healthz answers, and the staff app answers through Node;
#   - a restart applies no migrations;
#   - with NEXT_BIN, a new binary applies its new migrations on restart.
#
# Nothing is installed on this machine: everything happens in the container,
# which is removed at the end (KEEP=1 keeps it, to look around).
#
# Usage (from the repository root, after building):
#   cargo build -p huxley-server
#   pnpm --filter @usehuxley/web build        # and @usehuxley/portal
#   deploy/systemd/test-install.sh target/debug/huxley
#   NEXT_BIN=path/to/newer/huxley deploy/systemd/test-install.sh target/debug/huxley
#
# Needs podman. The binary must run in the container: its C library must be
# at least as new as the one the binary was built against, and any shared
# library it links (ldd) installed; libcrypto-awslc is, for builds that use
# the system AWS-LC. The default image is Arch Linux, which is current; for
# another distribution with systemd set BASE_IMAGE, and PKG_INSTALL to its
# package manager's command for the same packages.
set -euo pipefail

BIN=${1:?usage: test-install.sh <huxley binary>}
NEXT_BIN=${NEXT_BIN:-}
BASE_IMAGE=${BASE_IMAGE:-docker.io/library/archlinux:latest}
PKG_INSTALL=${PKG_INSTALL:-pacman -Syu --noconfirm --needed postgresql nodejs curl libcrypto-awslc && pacman -Scc --noconfirm}
IMAGE=${IMAGE:-localhost/huxley-systemd-test:latest}
NAME=${NAME:-huxley-systemd-test}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)

say() { printf '\n== %s\n' "$*"; }
fail() {
  printf '\nFAIL: %s\n' "$*" >&2
  podman exec "$NAME" journalctl -b --no-pager -n 80 -u huxley -u 'huxley-frontend@*' -u postgresql >&2 || true
  exit 1
}
cleanup() {
  if [[ ${KEEP:-0} == 1 ]]; then
    echo "Kept: podman exec -it $NAME bash   (then podman rm -f $NAME; podman rmi $IMAGE)"
    return
  fi
  podman rm -f "$NAME" >/dev/null 2>&1 || true
  [[ ${KEEP_IMAGE:-0} == 1 ]] || podman rmi "$IMAGE" >/dev/null 2>&1 || true
}
trap cleanup EXIT
x() { podman exec "$NAME" "$@"; }
sh_in() { podman exec "$NAME" sh -ec "$1"; }

say "Image $IMAGE (from $BASE_IMAGE)"
if ! podman image exists "$IMAGE"; then
  printf 'FROM %s\nRUN %s\n' "$BASE_IMAGE" "$PKG_INSTALL" | podman build -q -t "$IMAGE" -f - "$HERE" >/dev/null
fi

say "Boot systemd"
podman rm -f "$NAME" >/dev/null 2>&1 || true
# --privileged lets systemd set up the units' sandboxes (mount namespaces,
# seccomp). With rootless podman it is still confined to your user.
podman run -d --name "$NAME" --privileged --systemd=always "$IMAGE" /usr/lib/systemd/systemd >/dev/null
for _ in $(seq 30); do
  state=$(x systemctl is-system-running 2>/dev/null || true)
  [[ $state == running || $state == degraded ]] && break
  sleep 1
done

say "Install as docs/systemd.md says"
x install -d /etc/sysusers.d /etc/tmpfiles.d /usr/local/bin
podman cp "$HERE/huxley.sysusers.conf" "$NAME:/etc/sysusers.d/huxley.conf"
podman cp "$HERE/huxley.tmpfiles.conf" "$NAME:/etc/tmpfiles.d/huxley.conf"
x systemd-sysusers
x systemd-tmpfiles --create huxley.conf
podman cp "$BIN" "$NAME:/usr/local/bin/huxley"
x chmod 0755 /usr/local/bin/huxley
for unit in huxley.service huxley-frontend@.service huxley-agent-gateway.service; do
  podman cp "$HERE/$unit" "$NAME:/etc/systemd/system/$unit"
done
apps=()
for app in web portal; do
  [[ -d $ROOT/apps/$app/build ]] || continue
  apps+=("$app")
  podman cp "$ROOT/apps/$app/build" "$NAME:/opt/huxley/$app/build"
  sh_in "echo '{ \"type\": \"module\" }' > /opt/huxley/$app/package.json"
done
[[ ${#apps[@]} -gt 0 ]] || fail "no apps/web/build or apps/portal/build: build them first"
sh_in 'getent passwd huxley; stat -c "%U:%G %a %n" /etc/huxley /opt/huxley'

say "PostgreSQL"
as_postgres() { podman exec -w / "$NAME" setpriv --reuid=postgres --regid=postgres --init-groups "$@"; }
as_postgres initdb -D /var/lib/postgres/data --auth-local=peer --auth-host=scram-sha-256 >/dev/null
x systemctl start postgresql
pw=$(head -c 18 /dev/urandom | base64 | tr -d '+/=')
as_postgres psql -q -c "CREATE ROLE huxley LOGIN CREATEROLE CREATEDB PASSWORD '$pw'" -c 'CREATE DATABASE huxley OWNER huxley'

say "Settings and secrets"
sh_in "echo 'postgres://huxley:$pw@127.0.0.1:5432/huxley' > /etc/huxley/db_url
openssl rand -base64 32 > /etc/huxley/kek 2>/dev/null || head -c 32 /dev/urandom | base64 > /etc/huxley/kek
chmod 0600 /etc/huxley/db_url /etc/huxley/kek
cat > /etc/huxley/huxley.env <<EOF
HUXLEY_AUTH__PUBLIC_URL=https://huxley.example.com
HUXLEY_HTTP__PORTAL_PUBLIC_URL=https://support.example.com
HUXLEY_HTTP__BIND=127.0.0.1:8080
HUXLEY_HTTP__TRUST_FORWARDED_FOR=true
HUXLEY_TELEMETRY__LOG_FORMAT=json
HUXLEY_UPDATES__CHECK=false
EOF
for app in web portal; do
  port=3000; origin=https://huxley.example.com
  [ \$app = portal ] && port=3001 && origin=https://support.example.com
  printf 'PORT=%s\nHUXLEY_API_URL=http://127.0.0.1:8080\nORIGIN=%s\nBODY_SIZE_LIMIT=30M\nADDRESS_HEADER=X-Forwarded-For\nXFF_DEPTH=1\n' \$port \$origin > /etc/huxley/\$app.env
done"

say "Start the units"
x systemctl daemon-reload
units=(huxley)
for app in "${apps[@]}"; do units+=("huxley-frontend@$app"); done
x systemctl enable --now "${units[@]}" || fail "the units didn't start"

# As through the reverse proxy: the apps read the client's address from
# X-Forwarded-For (ADDRESS_HEADER) and fail a request without it.
wait_http() { # url, what
  for _ in $(seq 120); do
    code=$(x curl -s -o /dev/null -w '%{http_code}' -H 'X-Forwarded-For: 203.0.113.7' "$1" 2>/dev/null || true)
    [[ $code =~ ^[23] ]] && { echo "$2: HTTP $code"; return 0; }
    sleep 1
  done
  fail "$2 didn't answer at $1 (last: HTTP ${code:-none})"
}
# Migration log lines from huxley.service since a cursor.
migrate_log() { x journalctl -u huxley --no-pager -o cat --after-cursor="$1" | grep -E 'migrations|no migrations' || true; }
cursor() { x journalctl -u huxley -n 0 --show-cursor --no-pager | sed -n 's/^-- cursor: //p'; }

wait_http http://127.0.0.1:8080/healthz "huxley /healthz"
for app in "${apps[@]}"; do
  port=3000; [[ $app == portal ]] && port=3001
  wait_http "http://127.0.0.1:$port/" "huxley-frontend@$app"
done
for unit in "${units[@]}"; do
  user=$(x systemctl show -p User --value "$unit")
  pid=$(x systemctl show -p MainPID --value "$unit")
  runs_as=$(x ps -o user= -p "$pid")
  echo "$unit: User=$user, main process runs as $runs_as"
  [[ $runs_as == huxley ]] || fail "$unit runs as $runs_as"
done
x journalctl -u huxley --no-pager -o cat | grep -q 'applying database migrations' \
  || fail "the first start didn't migrate"

say "Restart: no migrations to apply"
c=$(cursor)
x systemctl restart huxley
wait_http http://127.0.0.1:8080/healthz "huxley /healthz"
log=$(migrate_log "$c")
echo "$log"
grep -q 'already up to date' <<<"$log" || fail "the restart didn't report an up-to-date database"
grep -q 'applying database migrations' <<<"$log" && fail "the restart applied migrations"

if [[ -n $NEXT_BIN ]]; then
  say "New binary: its migrations are applied"
  c=$(cursor)
  podman cp "$NEXT_BIN" "$NAME:/usr/local/bin/huxley"
  x systemctl restart huxley
  wait_http http://127.0.0.1:8080/healthz "huxley /healthz"
  log=$(migrate_log "$c")
  echo "$log"
  grep -q 'database migrations complete' <<<"$log" || fail "the new binary didn't migrate"
fi

say "Failed units"
x systemctl --failed --no-legend --plain | grep huxley && fail "a Huxley unit failed"
echo "none"
say "PASS"
