import { HUXLEY_API_URL } from '$app/env/private';

/**
 * Where map tiles load from (Settings → Maps, OpenStreetMap's tile server
 * by default), added to the Content Security Policy's `img-src` so site
 * maps can show them. Fetched from the API's public `/auth/map-tiles` and
 * kept briefly: every page's policy needs it.
 */
const TTL_MS = 30_000;
/** After a failed fetch, no tile origin is allowed this long before retrying. */
const RETRY_MS = 5_000;

let cached: { value: string | null; until: number } | null = null;
let pending: Promise<string | null> | null = null;

export async function mapTileOrigin(): Promise<string | null> {
	if (cached && cached.until > Date.now()) return cached.value;
	pending ??= fetch(`${HUXLEY_API_URL}/api/v1/auth/map-tiles`, {
		signal: AbortSignal.timeout(3000)
	})
		.then(async (r) => {
			if (!r.ok) throw new Error(`map tiles: ${r.status}`);
			const body = (await r.json()) as { origin?: string | null };
			return { value: safeOrigin(body.origin ?? null), ttl: TTL_MS };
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

/** Drops the cached origin (after Settings → Maps changes). */
export function forgetMapTileOrigin() {
	cached = null;
}

/** `scheme://host[:port]`, optionally `*.` before the host: nothing that could
 * add to the policy (the API checks this too). */
export function safeOrigin(origin: string | null): string | null {
	if (!origin) return null;
	return /^https?:\/\/(\*\.)?[a-z0-9.-]+(:\d{1,5})?$/i.test(origin) ? origin : null;
}

/** The policy with `origin` added to `img-src` (unchanged without one). */
export function withMapTiles(policy: string, origin: string | null): string {
	if (!origin) return policy;
	const parts = policy
		.split(';')
		.map((p) => p.trim())
		.filter(Boolean);
	const at = parts.findIndex((p) => p.startsWith('img-src '));
	if (at < 0) return policy;
	parts[at] = `${parts[at]} ${origin}`;
	return parts.join('; ');
}
