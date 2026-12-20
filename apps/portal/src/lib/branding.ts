/** The portal's look: brand name, accent colour, logo, theme. */
export type Branding = {
	name: string;
	accentColor: string;
	logo?: string | null;
	supportEmail?: string | null;
	/** The portal theme's CSS, built by the API (see ThemeStyle.svelte). */
	themeCss?: string | null;
};

export const DEFAULT_BRANDING: Branding = { name: 'Support portal', accentColor: '#4f46e5' };
