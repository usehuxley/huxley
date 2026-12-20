import { imageVersion, platformBranding } from '#lib/server/branding.ts';
import type { LayoutServerLoad } from './$types';

/**
 * The staff app's branding, for every page: the name in tab titles, and
 * versions of the custom images (served from /branding/*) and of the staff
 * theme (/theme.css), or `null` for Huxley's own. Cached in-process; client-side navigation doesn't re-run it.
 */
export const load: LayoutServerLoad = async () => {
	const branding = await platformBranding();
	return {
		platform: {
			name: branding.name ?? 'Huxley',
			logo: imageVersion(branding.signInLogo),
			favicon: imageVersion(branding.favicon),
			theme: imageVersion(branding.themeCss)
		}
	};
};
