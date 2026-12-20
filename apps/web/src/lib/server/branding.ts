import { createHash } from 'node:crypto';
import { HUXLEY_API_URL } from '$app/env/private';
import { createHuxleyClient } from '@usehuxley/api-client';

/** The staff app's branding, set at the root organization (`null`: Huxley's own). */
export type PlatformBranding = {
	name: string | null;
	signInLogo: string | null;
	favicon: string | null;
	/** The staff theme's CSS (built by the API from validated values). */
	themeCss: string | null;
};

const NONE: PlatformBranding = { name: null, signInLogo: null, favicon: null, themeCss: null };
/** How long a fetched copy is used; saving a setting here forgets it at once. */
const TTL_MS = 30_000;
/** After a failed fetch, Huxley's own branding is used this long before retrying. */
const RETRY_MS = 5_000;

let cached: { value: PlatformBranding; until: number } | null = null;
let pending: Promise<PlatformBranding> | null = null;

/**
 * The platform branding, from a small in-process cache: every page's layout
 * reads it, so it mustn't cost an API call per request.
 */
export async function platformBranding(): Promise<PlatformBranding> {
	if (cached && cached.until > Date.now()) return cached.value;
	pending ??= createHuxleyClient(HUXLEY_API_URL)
		.GET('/api/v1/auth/branding', { signal: AbortSignal.timeout(3000) })
		.then((r) => {
			if (!r.data) throw new Error('no branding');
			const value: PlatformBranding = {
				name: r.data.name ?? null,
				signInLogo: r.data.signInLogo ?? null,
				favicon: r.data.favicon ?? null,
				themeCss: r.data.themeCss ?? null
			};
			cached = { value, until: Date.now() + TTL_MS };
			return value;
		})
		.catch(() => {
			cached = { value: cached?.value ?? NONE, until: Date.now() + RETRY_MS };
			return cached.value;
		})
		.finally(() => {
			pending = null;
		});
	return pending;
}

/** Drops the cached copy (after a platform setting changes). */
export function forgetPlatformBranding() {
	cached = null;
}

/** A short fingerprint of an image or stylesheet, for cache-busting its URL. */
export function imageVersion(dataUrl: string | null): string | null {
	return dataUrl ? createHash('sha256').update(dataUrl).digest('hex').slice(0, 12) : null;
}

/**
 * Serves generated CSS from this origin (so `style-src 'self'` covers it):
 * cached for good when asked for by its current version.
 */
export function cssResponse(css: string | null, version: string | null): Response {
	if (!css) return new Response('Not found', { status: 404 });
	const fresh = version !== null && version === imageVersion(css);
	return new Response(css, {
		headers: {
			'content-type': 'text/css; charset=utf-8',
			'cache-control': fresh ? 'public, max-age=31536000, immutable' : 'public, max-age=60',
			'x-content-type-options': 'nosniff'
		}
	});
}

/**
 * Serves a `data:` URL setting as an image. SVGs can carry script, so the
 * response is sandboxed and can't run any if opened directly.
 */
export function imageResponse(dataUrl: string | null, version: string | null): Response {
	const match = dataUrl?.match(/^data:([a-z0-9.+/-]+);base64,(.+)$/i);
	if (!dataUrl || !match) return new Response('Not found', { status: 404 });
	const fresh = version !== null && version === imageVersion(dataUrl);
	return new Response(Buffer.from(match[2], 'base64'), {
		headers: {
			'content-type': match[1],
			'cache-control': fresh ? 'public, max-age=31536000, immutable' : 'public, max-age=60',
			'content-security-policy': "default-src 'none'; style-src 'unsafe-inline'; sandbox",
			'x-content-type-options': 'nosniff'
		}
	});
}
