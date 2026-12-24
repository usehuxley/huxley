#!/bin/sh
# Installs a packed @usehuxley/sdk tarball into a new project outside the
# workspace, then builds a workflow with its CLI, imports it from plain
# JavaScript and type-checks a workflow against its .d.ts files. Proves the
# package works for someone who installs it from npm.
#
#   sh scripts/smoke-test.sh path/to/usehuxley-sdk-x.y.z.tgz
set -eu

tarball=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
dir=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/huxley-sdk-smoke.XXXXXX")
trap 'rm -rf "$dir"' EXIT
cd "$dir"

cat > package.json <<'JSON'
{ "name": "sdk-smoke", "private": true, "type": "module" }
JSON
npm install --no-audit --no-fund --loglevel=error "$tarball" typescript@^6 @types/node@^24

mkdir src
cat > src/greet.workflow.ts <<'TS'
import { defineInputs, input, ref, step, text, trigger, workflow } from '@usehuxley/sdk';

const inputs = defineInputs({ name: input.string({ title: 'Who to greet' }) });

export default workflow({
	key: 'greet',
	name: 'Greet someone',
	triggers: [trigger.manual()],
	inputs: inputs.schema,
	steps: [step('say', 'transform', { output: text`Hello, ${inputs.refs.name}` })],
	outputs: { line: ref.steps.say.output }
});
TS
cat > tsconfig.json <<'JSON'
{
	"compilerOptions": {
		"strict": true,
		"target": "es2024",
		"module": "nodenext",
		"moduleResolution": "nodenext",
		"verbatimModuleSyntax": true,
		"allowImportingTsExtensions": true,
		"erasableSyntaxOnly": true,
		"noEmit": true,
		"types": ["node"]
	},
	"include": ["src"]
}
JSON

echo '--- type-check against the published types'
npx tsc -p tsconfig.json

echo '--- huxley-sdk build'
npx huxley-sdk build src --out dist
test -f dist/greet.json
grep -q '"apiVersion": *"usehuxley.io/v1"' dist/greet.json
grep -q '"key": *"greet"' dist/greet.json

echo '--- import from JavaScript'
node --input-type=module -e "
import { workflow, step } from '@usehuxley/sdk';
const wf = workflow({ key: 'js', name: 'From JS', steps: [step('a', 'transform', { output: 1 })] });
if (wf.apiVersion !== 'usehuxley.io/v1') throw new Error('unexpected: ' + JSON.stringify(wf));
console.log('imported, built', wf.metadata.key);
"
echo 'smoke test passed'
