#!/bin/sh
# Checks a packed @usehuxley/sdk tarball the way npm users will get it:
# - publint: package.json fields, exports and files point at what's packed.
# - arethetypeswrong: the types resolve under Node's ESM and bundler
#   resolution (the package is ESM-only, so the CommonJS and node10 modes are
#   skipped).
# - what's in it: no tests, fixtures, TypeScript configs or env files, every
#   source map's sources are packed, and the tarball stays small.
#
#   sh scripts/lint-package.sh path/to/usehuxley-sdk-x.y.z.tgz   (from packages/sdk)
set -eu

tarball=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")

echo '--- publint'
pnpm exec publint run "$tarball" --strict

echo '--- arethetypeswrong'
pnpm exec attw "$tarball" --profile esm-only

echo '--- contents'
dir=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/huxley-sdk-lint.XXXXXX")
trap 'rm -rf "$dir"' EXIT
tar -xzf "$tarball" -C "$dir"
cd "$dir/package"
bad=$(find . -type f \( -name '*.test.*' -o -path './test/*' -o -path './scripts/*' \
	-o -name 'tsconfig*.json' -o -name '.env*' -o -name '.npmrc' -o -name '*.tgz' \
	-o -name '*.pem' -o -name '*.key' \) | sort)
if [ -n "$bad" ]; then
	echo "Files that shouldn't be published:"
	echo "$bad"
	exit 1
fi
node --input-type=module -e "
import { readFileSync, existsSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
let missing = 0;
for (const f of readdirSync('dist', { recursive: true })) {
	if (!f.endsWith('.map')) continue;
	const map = JSON.parse(readFileSync(join('dist', f), 'utf8'));
	for (const s of map.sources) {
		const p = join('dist', dirname(f), map.sourceRoot ?? '', s);
		if (!existsSync(p)) { console.error('dist/' + f + ' points at ' + p + ', which is not packed'); missing++; }
	}
}
if (missing) process.exit(1);
console.log('source maps: every source is packed');
"
size=$(wc -c < "$tarball")
echo "tarball: $size bytes"
# About 110 kB today (mostly the HWF types). Catch an accidental node_modules or similar.
if [ "$size" -gt 1000000 ]; then
	echo "The tarball is over 1 MB; check what's in it."
	exit 1
fi
echo 'package lint passed'
