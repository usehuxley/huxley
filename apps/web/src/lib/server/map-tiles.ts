import { HUXLEY_API_URL } from '$app/env/private';
import { tileOriginCache } from '@usehuxley/maps/csp';

/**
 * Where map tiles load from (Settings → Maps, OpenStreetMap's tile server
 * by default), added to the Content Security Policy's `img-src` so site
 * maps can show them (sc-259).
 */
const tiles = tileOriginCache(() => HUXLEY_API_URL);

export const mapTileOrigin = () => tiles.get();

/** Drops the cached origin (after Settings → Maps changes). */
export const forgetMapTileOrigin = () => tiles.forget();
