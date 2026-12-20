import { HUXLEY_API_URL } from '$app/env/private';

/**
 * The operator's custom stylesheet for the client portal (`[ui]` in the server's
 * configuration, docs/theming.md), fetched from the API and served from this
 * origin at /custom.css, linked after everything else in app.html. It only
 * changes when the API restarts, so a copy is kept for a minute.
 */
export type CustomCss = { css: string; version: string } | null;

/** The placeholder in app.html the link replaces. */
export const CUSTOM_CSS_PLACEHOLDER = '%huxley.custom_css%';

const TTL_MS = 60_000;
/** After a failed fetch, none is used this long before retrying. */
const RETRY_MS = 5_000;

let cached: { value: CustomCss; until: number } | null = null;
let pending: Promise<CustomCss> | null = null;

export async function customCss(): Promise<CustomCss> {
	if (cached && cached.until > Date.now()) return cached.value;
	pending ??= fetch(`${HUXLEY_API_URL}/api/portal/v1/custom.css`, {
		signal: AbortSignal.timeout(3000)
	})
		.then(async (r) => {
			if (r.status === 404) return { value: null, ttl: TTL_MS };
			if (!r.ok) throw new Error(`custom CSS: ${r.status}`);
			const version = (r.headers.get('etag') ?? '').replaceAll('"', '');
			return { value: { css: await r.text(), version }, ttl: TTL_MS };
		})
		.catch(() => ({ value: cached?.value ?? null, ttl: RETRY_MS }))
		.then(({ value, ttl }) => {
			cached = { value, until: Date.now() + ttl };
			return value;
		})
		.finally(() => {
			pending = null;
		});
	return pending;
}

/** The `<link>` for app.html (nothing without a custom stylesheet). */
export async function customCssLink(): Promise<string> {
	const custom = await customCss();
	if (!custom) return '';
	return `<link rel="stylesheet" href="/custom.css?v=${encodeURIComponent(custom.version)}" />`;
}

/** Serves it from this origin. */
export async function customCssResponse(version: string | null): Promise<Response> {
	const custom = await customCss();
	if (!custom) return new Response('Not found', { status: 404 });
	return new Response(custom.css, {
		headers: {
			'content-type': 'text/css; charset=utf-8',
			'cache-control':
				version === custom.version ? 'public, max-age=31536000, immutable' : 'public, max-age=60',
			'x-content-type-options': 'nosniff'
		}
	});
}
