// Publishes the Huxley API's OpenAPI document with the site, at
// /api/v1/openapi.json, from the copy CI keeps current
// (packages/api-client/openapi.json), and the reference that renders it at
// /api/reference/: the page in api-reference/ and Scalar's prebuilt
// standalone bundle, served from this site rather than a CDN.
import { copyFileSync, mkdirSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const dist = join(here, '..', '.vitepress', 'dist');

const spec = join(dist, 'api', 'v1');
mkdirSync(spec, { recursive: true });
copyFileSync(
	join(here, '..', '..', '..', 'packages', 'api-client', 'openapi.json'),
	join(spec, 'openapi.json')
);

const reference = join(dist, 'api', 'reference');
mkdirSync(reference, { recursive: true });
const page = join(here, '..', 'api-reference');
for (const name of readdirSync(page)) copyFileSync(join(page, name), join(reference, name));
// The package doesn't export the bundle's path: take it from node_modules.
const scalar = join(here, '..', 'node_modules', '@scalar', 'api-reference', 'dist', 'browser', 'standalone.js');
copyFileSync(scalar, join(reference, 'scalar.js'));
console.log('copied the OpenAPI document and the API reference');
