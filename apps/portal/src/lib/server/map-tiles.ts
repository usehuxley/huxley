import { HUXLEY_API_URL } from '$app/env/private';
import { tileOriginCache } from '@usehuxley/maps/csp';

/**
 * Where map tiles load from (Settings → Maps), added to the portal's
 * Content Security Policy's `img-src` so the Sites page's map can show
 * them (sc-295).
 */
const tiles = tileOriginCache(() => HUXLEY_API_URL);

export const mapTileOrigin = () => tiles.get();
