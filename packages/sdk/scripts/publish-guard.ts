/**
 * `prepublishOnly`: `@usehuxley/sdk` is published only by the
 * `sdk-publish.yml` workflow (with approval on the `npm` environment), never
 * by `npm publish` or `pnpm publish` on someone's machine.
 */
const ref = process.env.GITHUB_WORKFLOW_REF ?? '';
if (!ref.includes('/.github/workflows/sdk-publish.yml@')) {
	console.error(
		'@usehuxley/sdk is published by the "Publish SDK" GitHub workflow (sdk-publish.yml), not by hand.'
	);
	process.exit(1);
}
