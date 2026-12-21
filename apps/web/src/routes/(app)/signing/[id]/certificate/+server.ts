import type { RequestHandler } from '@sveltejs/kit';
import { streamPdf } from '#lib/signing/server.ts';

export const GET: RequestHandler = (event) =>
	streamPdf(
		event,
		`/api/v1/sign/envelopes/${encodeURIComponent(event.params.id ?? '')}/certificate`
	);
