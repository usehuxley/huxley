#!/usr/bin/env node
// Imports every server chunk of a built SvelteKit app from a copy with no
// node_modules, as the production image runs it (adapter-node bundles
// devDependencies only; docker/frontend.Dockerfile ships no node_modules).
// A package left external fails here instead of as a 500 in production.
//   node scripts/check-ssr-bundle.mjs apps/web/build
import {
  cpSync,
  existsSync,
  mkdtempSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const build = resolve(process.argv[2] ?? "build");
const dir = mkdtempSync(join(tmpdir(), "huxley-ssr-"));
try {
  cpSync(build, join(dir, "build"), { recursive: true });
  writeFileSync(join(dir, "package.json"), '{ "type": "module" }');
  // Page and shared modules only: the server entry starts listening.
  const root = join(dir, "build", "server");
  const files = ["chunks", "entries", "nodes"]
    .filter((sub) => existsSync(join(root, sub)))
    .flatMap((sub) =>
      readdirSync(join(root, sub), { recursive: true })
        .filter((f) => String(f).endsWith(".js"))
        .map((f) => join(sub, String(f))),
    );
  const missing = [];
  for (const file of files) {
    try {
      await import(pathToFileURL(join(root, String(file))).href);
    } catch (e) {
      if (e?.code === "ERR_MODULE_NOT_FOUND")
        missing.push(`${file}: ${e.message.split("\n")[0]}`);
    }
  }
  if (missing.length) {
    console.error("Server chunks import packages the production image lacks:");
    for (const m of missing) console.error(`  ${m}`);
    console.error("Move them to devDependencies so adapter-node bundles them.");
    process.exit(1);
  }
  console.log(`${files.length} server modules load without node_modules.`);
} finally {
  rmSync(dir, { recursive: true, force: true });
}
// A module may leave timers or sockets open: don't wait for them.
process.exit(process.exitCode ?? 0);
