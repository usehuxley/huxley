import type { Handle, HandleServerError } from '@sveltejs/kit/hooks';
import { STYLE_NONCE_PLACEHOLDER, styleNonce, withStyleNonce } from '#lib/server/csp.ts';
import { CUSTOM_CSS_PLACEHOLDER, customCssLink } from '#lib/server/custom-css.ts';
import { mapTileOrigin } from '#lib/server/map-tiles.ts';
import { withMapTiles } from '@usehuxley/maps/csp';

/**
 * Security headers for every response. The Content Security Policy is set by
 * SvelteKit itself (see `csp` in vite.config.ts) so it can add nonces.
 * HSTS is left to the TLS-terminating proxy (Caddy in the compose stack).
 */
const SECURITY_HEADERS: Record<string, string> = {
	'X-Content-Type-Options': 'nosniff',
	'X-Frame-Options': 'DENY',
	'Referrer-Policy': 'strict-origin-when-cross-origin',
	'Permissions-Policy': 'camera=(), microphone=(), geolocation=(), payment=()',
	'Cross-Origin-Opener-Policy': 'same-origin'
};

export const handle: Handle = async ({ event, resolve }) => {
	// A nonce for the theme's style element (see lib/server/csp.ts and
	// ThemeStyle.svelte).
	const nonce = styleNonce();
	const response = await resolve(event, {
		transformPageChunk: async ({ html }) => {
			const page = html.replaceAll(STYLE_NONCE_PLACEHOLDER, nonce);
			// The operator's custom stylesheet, last in <head> (docs/theming.md).
			return page.includes(CUSTOM_CSS_PLACEHOLDER)
				? page.replace(CUSTOM_CSS_PLACEHOLDER, await customCssLink())
				: page;
		}
	});
	const policy = response.headers.get('content-security-policy');
	if (policy) {
		// The Sites page's map loads tiles from the server set in Settings → Maps.
		const tiles = await mapTileOrigin();
		response.headers.set(
			'content-security-policy',
			withMapTiles(withStyleNonce(policy, nonce), tiles)
		);
	}
	for (const [name, value] of Object.entries(SECURITY_HEADERS)) {
		if (!response.headers.has(name)) response.headers.set(name, value);
	}
	return response;
};

/**
 * Unexpected errors (not `error(...)` or SvelteKit's own, like a 404): logged
 * with an id, and the error page shows only that id, never the details.
 */
export const handleError: HandleServerError = ({ error, event, kind }) => {
	if (kind !== 'unknown') return;
	const errorId = crypto.randomUUID();
	console.error(
		JSON.stringify({
			level: 'ERROR',
			message: 'unexpected error',
			errorId,
			method: event.request.method,
			path: event.url.pathname,
			error: error instanceof Error ? (error.stack ?? error.message) : String(error)
		})
	);
	return { errorId };
};
