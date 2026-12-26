#!/bin/sh
# Squid with Kerberos (negotiate_kerberos_auth) and a throwaway MIT KDC,
# for the agent's opt-in Kerberos proxy test (sc-300). Needs MIT Kerberos
# on the host (krb5kdc, kdb5_util, kadmin.local) and docker (or ENGINE).
#
#   eval "$(crates/huxley-agent/tests/proxies/squid-kerberos.sh DIR PORT KDC_PORT)"
#   cargo test -p huxley-agent --test relay through_squid_with_kerberos
#
# DIR (made if missing) holds the KDC, the keytabs and krb5.conf; it prints
# the environment for the test: KRB5_CONFIG, the client keytab
# (KRB5_CLIENT_KTNAME, principal agent@TEST.LOCAL), KRB5CCNAME, and
# HUXLEY_TEST_SQUID_KERBEROS=localhost:PORT (so the proxy's service is
# HTTP/localhost). alice@TEST.LOCAL has the password "alice-s3cret", for
# Kerberos with a password (sc-320). Stop it with: kill "$(cat DIR/kdc.pid)";
# $ENGINE stop huxley-test-squid-krb
set -eu
dir=$(mkdir -p "$1" && cd "$1" && pwd)
port=${2:-3129}
kdc_port=${3:-18896}
engine=${ENGINE:-docker}
here=$(cd "$(dirname "$0")" && pwd)
cat > "$dir/krb5.conf" <<CONF
[libdefaults]
  default_realm = TEST.LOCAL
  dns_canonicalize_hostname = false
  rdns = false
  dns_lookup_kdc = false
  udp_preference_limit = 1
  # "localhost" is a short name: don't let krb5 1.18+ qualify it
  # (HTTP/localhost.@TEST.LOCAL).
  qualify_shortname = ""
[realms]
  TEST.LOCAL = {
    kdc = 127.0.0.1:$kdc_port
  }
[domain_realm]
  localhost = TEST.LOCAL
CONF
cat > "$dir/kdc.conf" <<CONF
[kdcdefaults]
  kdc_ports = $kdc_port
  kdc_tcp_ports = $kdc_port
[realms]
  TEST.LOCAL = {
    database_name = $dir/principal
    key_stash_file = $dir/stash
    acl_file = $dir/kadm5.acl
  }
CONF
: > "$dir/kadm5.acl"
export KRB5_CONFIG="$dir/krb5.conf" KRB5_KDC_PROFILE="$dir/kdc.conf"
rm -f "$dir"/principal* "$dir"/*.keytab
kdb5_util create -s -r TEST.LOCAL -P throwaway-master > /dev/null
kadmin.local -q "addprinc -randkey HTTP/localhost@TEST.LOCAL" > /dev/null
kadmin.local -q "addprinc -randkey agent@TEST.LOCAL" > /dev/null
kadmin.local -q "addprinc -pw alice-s3cret alice@TEST.LOCAL" > /dev/null
kadmin.local -q "ktadd -k $dir/http.keytab HTTP/localhost@TEST.LOCAL" > /dev/null
kadmin.local -q "ktadd -k $dir/agent.keytab agent@TEST.LOCAL" > /dev/null
chmod 644 "$dir/http.keytab"
krb5kdc -P "$dir/kdc.pid"
sed -e "s/^http_port 127.0.0.1:3128$/http_port 127.0.0.1:$port/" \
    -e "s|^auth_param basic program .*|auth_param negotiate program /usr/lib/squid/negotiate_kerberos_auth -s HTTP/localhost@TEST.LOCAL -k /etc/squid/http.keytab|" \
    -e "/^auth_param basic realm/d" \
    "$here/squid.conf" > "$dir/squid.conf"
chmod 644 "$dir/squid.conf" "$dir/krb5.conf"
"$engine" run -d --rm --name huxley-test-squid-krb --network host \
  -e KRB5_CONFIG=/etc/squid/krb5.conf -e KRB5_KTNAME=/etc/squid/http.keytab \
  -v "$dir/squid.conf:/etc/squid/squid.conf:ro" \
  -v "$dir/krb5.conf:/etc/squid/krb5.conf:ro" \
  -v "$dir/http.keytab:/etc/squid/http.keytab:ro" \
  docker.io/ubuntu/squid:7.2-26.04 > /dev/null
for _ in $(seq 1 60); do
  code=$(curl -s -o /dev/null -w '%{http_code}' -m 2 -x "http://127.0.0.1:$port" http://127.0.0.1:1/ || true)
  [ "$code" = 407 ] && break
  sleep 1
done
[ "$code" = 407 ] || { "$engine" logs huxley-test-squid-krb >&2; echo "squid didn't start" >&2; exit 1; }
echo "export KRB5_CONFIG='$dir/krb5.conf' KRB5_CLIENT_KTNAME='$dir/agent.keytab' KRB5CCNAME='MEMORY:huxley-test' HUXLEY_TEST_SQUID_KERBEROS='localhost:$port'"
