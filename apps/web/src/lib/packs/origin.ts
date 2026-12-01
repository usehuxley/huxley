import type { components } from '@usehuxley/api-client';

export type PackOrigin = components['schemas']['PackOrigin'];

/** "From Widgets 1.3.0", with ", edited here" once someone changed it. */
export function fromPack(pack: PackOrigin | null | undefined): string {
	if (!pack) return '';
	return `From ${pack.name} ${pack.version}${pack.edited ? ', edited here' : ''}`;
}
