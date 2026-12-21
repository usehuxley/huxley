import type { RequestHandler } from '@sveltejs/kit';
import { signingPdf } from '../../proxy.ts';

/** The document to sign: shown on the page, or downloaded (`?download`). */
export const GET: RequestHandler = (event) =>
	signingPdf(event, 'document', event.url.searchParams.has('download'));
