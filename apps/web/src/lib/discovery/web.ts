// The web pages a discovered device offers (ADR-158), from its `services`:
// one line each, for the Discovery page and the asset's Network card.

export type WebPage = {
	/** The address it was found on (a device can have several). */
	ip?: string | null;
	port?: number | null;
	server?: string | null;
	title?: string | null;
	/** The last URL asked, when redirects were followed (sc-421). */
	url?: string | null;
	/** It offers only TLS older than 1.2: no title could be read (sc-421). */
	legacyTls?: boolean;
};

/** The device's web pages, one per address and port (sc-427), from its
 * `services` (anything else is ignored). */
export const webPages = (services: unknown): WebPage[] => {
	const http = (services as { http?: unknown } | null)?.http;
	return Array.isArray(http)
		? http.filter((w): w is WebPage => typeof w === 'object' && w !== null)
		: [];
};

/** One page as a line, e.g. `:80 "Router Login" → https://192.168.1.1/login`;
 * with its address first when `withIp` (`192.168.1.1:80 …`, `[fd00::1]:443 …`). */
export const webLine = (w: WebPage, withIp = false): string => {
	const ip = withIp && w.ip ? w.ip : '';
	return [
		w.port ? `${ip.includes(':') ? `[${ip}]` : ip}:${w.port}` : ip,
		w.title ? `"${w.title}"` : !w.legacyTls && w.server ? w.server : '',
		w.url ? `→ ${w.url}` : '',
		w.legacyTls ? '(legacy TLS only)' : ''
	]
		.filter(Boolean)
		.join(' ');
};

/** Every page as a line, naming the address only when they're on more
 * than one. */
export const webLines = (services: unknown): string[] => {
	const pages = webPages(services);
	const several = new Set(pages.map((w) => w.ip).filter(Boolean)).size > 1;
	return pages.map((w) => webLine(w, several));
};
