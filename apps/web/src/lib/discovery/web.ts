// The web pages a discovered device offers (ADR-158), from its `services`:
// one line each, for the Discovery page.

export type WebPage = {
	port?: number | null;
	server?: string | null;
	title?: string | null;
	/** The last URL asked, when redirects were followed (sc-421). */
	url?: string | null;
	/** It offers only TLS older than 1.2: no title could be read (sc-421). */
	legacyTls?: boolean;
};

/** The device's web pages, from its `services` (anything else is ignored). */
export const webPages = (services: unknown): WebPage[] => {
	const http = (services as { http?: unknown } | null)?.http;
	return Array.isArray(http)
		? http.filter((w): w is WebPage => typeof w === 'object' && w !== null)
		: [];
};

/** One page as a line, e.g. `:80 "Router Login" → https://192.168.1.1/login`. */
export const webLine = (w: WebPage): string =>
	[
		w.port ? `:${w.port}` : '',
		w.title ? `"${w.title}"` : !w.legacyTls && w.server ? w.server : '',
		w.url ? `→ ${w.url}` : '',
		w.legacyTls ? '(legacy TLS only)' : ''
	]
		.filter(Boolean)
		.join(' ');
