import { fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { apiHeaders, apiUrl } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { withheld } from '#lib/server/withheld.ts';

/** A failed form action with the API's message. */
export function failed(status: number, problem: unknown, fallback: string) {
	return fail(status, { message: problemMessage(problem, fallback) });
}

/** Parses a JSON form field the page built (`payload`). */
export function payload<T>(form: FormData, name = 'payload'): T | null {
	try {
		return JSON.parse(formString(form, name)) as T;
	} catch {
		return null;
	}
}

/** Sends a PDF (and other form fields) to an upload route of the API. */
export async function uploadPdf(
	event: RequestEvent,
	path: string,
	file: File,
	fields: Record<string, string>
) {
	const body = new FormData();
	for (const [k, v] of Object.entries(fields)) if (v) body.append(k, v);
	body.append('file', file, file.name);
	const res = await fetch(`${apiUrl}${path}`, {
		method: 'POST',
		headers: apiHeaders(event),
		body
	});
	const json: unknown = await res.json().catch(() => null);
	return { ok: res.ok, status: res.status, json };
}

/** Streams a PDF from the API. */
export async function streamPdf(event: RequestEvent, path: string) {
	const upstream = await fetch(`${apiUrl}${path}`, {
		headers: apiHeaders(event),
		signal: event.request.signal
	}).catch(() => null);
	const scan = await withheld(upstream);
	if (scan) return scan;
	if (!upstream?.ok || !upstream.body) {
		return new Response('Could not get the document.', { status: upstream?.status ?? 503 });
	}
	const headers = new Headers({ 'x-content-type-options': 'nosniff', 'cache-control': 'no-store' });
	for (const name of ['content-type', 'content-disposition']) {
		const value = upstream.headers.get(name);
		if (value) headers.set(name, value);
	}
	return new Response(upstream.body, { headers });
}
