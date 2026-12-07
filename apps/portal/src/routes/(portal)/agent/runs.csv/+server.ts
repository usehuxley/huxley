import { HUXLEY_API_URL } from '$app/env/private';
import type { RequestHandler } from '@sveltejs/kit';
import { PORTAL_COOKIE } from '#lib/session.ts';

/** The run history on the company's devices as CSV, as the visitor. */
export const GET: RequestHandler = async (event) => {
	const token = event.cookies.get(PORTAL_COOKIE);
	const headers: Record<string, string> = {
		'x-requested-with': 'huxley',
		'x-forwarded-for': event.getClientAddress()
	};
	if (token) headers.cookie = `${PORTAL_COOKIE}=${token}`;
	const upstream = await fetch(`${HUXLEY_API_URL}/api/portal/v1/agents/runs?format=csv`, {
		headers,
		signal: event.request.signal
	}).catch(() => null);
	if (!upstream?.ok || !upstream.body) {
		return new Response('Could not get the runs.', { status: upstream?.status ?? 503 });
	}
	const out = new Headers();
	for (const name of ['content-type', 'content-disposition']) {
		const value = upstream.headers.get(name);
		if (value) out.set(name, value);
	}
	return new Response(upstream.body, { headers: out });
};
