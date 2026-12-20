import { cssResponse, platformBranding } from '#lib/server/branding.ts';
import type { RequestHandler } from './$types';

/** The staff theme (no session needed: the sign-in page wears it too). */
export const GET: RequestHandler = async ({ url }) =>
	cssResponse((await platformBranding()).themeCss, url.searchParams.get('v'));
