#!/usr/bin/env bash
# Installs Playwright's Chromium for the web tests on a CI runner.
#
# The browser comes from Playwright's CDN (and actions/cache, when the
# version hasn't changed). The system libraries it needs are already on
# GitHub's Ubuntu images, which ship Chrome; apt runs only if one is
# missing. Each apt run re-reads the package index, and when Ubuntu's
# mirror crawls (32 kB/s on 2026-12-08) that alone took over 7 minutes.
set -uo pipefail

for attempt in 1 2 3; do
  timeout 180 pnpm --filter @usehuxley/web exec playwright install chromium && break
  echo "playwright download attempt $attempt failed or stalled; retrying"
  [ "$attempt" = 3 ] && exit 1
done

shell=$(find "${PLAYWRIGHT_BROWSERS_PATH:-$HOME/.cache/ms-playwright}" -type f \
  \( -name headless_shell -o -name chrome \) -path '*chrom*' | head -1)
if [ -z "$shell" ]; then
  echo "::error::no Chromium binary after the download"
  exit 1
fi
missing=$(ldd "$shell" | grep 'not found' || true)
if [ -z "$missing" ]; then
  echo "Chromium's libraries are all present ($shell)"
  exit 0
fi
echo "Missing libraries, installing them with apt:"
echo "$missing"
timeout 600 pnpm --filter @usehuxley/web exec playwright install-deps chromium
