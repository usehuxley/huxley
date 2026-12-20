import { page } from '$app/state';

/** The staff app's branding from the root layout (see routes/+layout.server.ts). */
export type PlatformInfo = { name: string; logo: string | null; favicon: string | null };

const HUXLEY: PlatformInfo = { name: 'Huxley', logo: null, favicon: null };

/** The platform branding for the current page (Huxley's own when unset). */
export function platformInfo(): PlatformInfo {
	return (page.data as { platform?: PlatformInfo }).platform ?? HUXLEY;
}

/** The name in tab titles and on the sign-in page: "Huxley" unless rebranded. */
export function platformName(): string {
	return platformInfo().name;
}
