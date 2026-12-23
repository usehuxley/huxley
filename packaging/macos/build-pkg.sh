#!/bin/sh
# Builds the Huxley agent's macOS installer (unsigned for now: signing and
# notarization come with the project's Apple Developer ID).
#
#   ./build-pkg.sh VERSION path/to/huxley-agent out.pkg
#
# The binary should be universal (lipo of x86_64 and arm64).
set -eu
version="$1"
binary="$2"
out="$3"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(mktemp -d)"
trap 'rm -rf "$root"' EXIT

install -d "$root/usr/local/libexec" "$root/Library/LaunchDaemons"
install -m 0755 "$binary" "$root/usr/local/libexec/huxley-agent"
install -m 0644 "$here"/com.usehuxley.agent.core.plist "$here"/com.usehuxley.agent.net.plist "$here"/com.usehuxley.agent.exec.plist \
    "$here"/com.usehuxley.agent.relay.plist \
    "$root/Library/LaunchDaemons/"

pkgbuild \
    --root "$root" \
    --scripts "$here/scripts" \
    --identifier com.usehuxley.agent \
    --version "$version" \
    --install-location / \
    "$out"
