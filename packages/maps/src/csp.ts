// The Content Security Policy's part in maps (sc-259): tiles load from the
// server set in Settings → Maps, so both apps add its origin to `img-src`.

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

const TTL_MS = 30_000;
/** After a failed fetch, no tile origin is allowed this long before retrying. */
const RETRY_MS = 5_000;

/**
 * Where map tiles load from, fetched from the API's public
 * `/api/v1/auth/map-tiles` and kept briefly: every page's policy needs it.
 */
export function tileOriginCache(apiUrl: () => string) {
	let cached: { value: string | null; until: number } | null = null;
	let pending: Promise<string | null> | null = null;
	return {
		async get(): Promise<string | null> {
			if (cached && cached.until > Date.now()) return cached.value;
			pending ??= fetch(`${apiUrl()}/api/v1/auth/map-tiles`, {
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
		},
		/** Drops the cached origin (after Settings → Maps changes). */
		forget() {
			cached = null;
		}
	};
}
