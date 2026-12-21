import type { RequestHandler } from '@sveltejs/kit';
import { signingPdf } from '../../proxy.ts';

/** The signed copy, once everyone has signed and it's sealed. */
export const GET: RequestHandler = (event) => signingPdf(event, 'final', true);
