import { imageResponse, platformBranding } from '#lib/server/branding.ts';
import type { RequestHandler } from './$types';

/** The staff app's custom favicon (no session needed: tabs ask for it anywhere). */
export const GET: RequestHandler = async ({ url }) =>
	imageResponse((await platformBranding()).favicon, url.searchParams.get('v'));
