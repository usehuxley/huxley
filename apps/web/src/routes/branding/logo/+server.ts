import { imageResponse, platformBranding } from '#lib/server/branding.ts';
import type { RequestHandler } from './$types';

/** The custom staff sign-in logo (shown before anyone signs in). */
export const GET: RequestHandler = async ({ url }) =>
	imageResponse((await platformBranding()).signInLogo, url.searchParams.get('v'));
