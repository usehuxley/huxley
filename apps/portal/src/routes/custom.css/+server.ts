import { customCssResponse } from '#lib/server/custom-css.ts';
import type { RequestHandler } from './$types';

/** The operator's custom stylesheet, if the server has one configured. */
export const GET: RequestHandler = ({ url }) => customCssResponse(url.searchParams.get('v'));
