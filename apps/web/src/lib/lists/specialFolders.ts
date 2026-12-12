/**
 * The engine lists' special folders (ItemList), always at the top of the
 * top level: **System**, for items from Huxley's built-in packs, and
 * **Packs**, for items from packs you install (a folder for each pack in
 * each). The API makes them when the first such item is installed
 * (huxley-db's `folders::file_installed`); until then the list shows a
 * placeholder for each, which opens onto an empty folder and takes nothing:
 * no new folders, renames or drops.
 */
import type { components } from '@usehuxley/api-client';

type Folder = components['schemas']['Folder'];

/** The placeholders' ids (`?folder=`), which no real folder's (a UUID) can be. */
export const PLACEHOLDER_SYSTEM = 'system';
export const PLACEHOLDER_PACKS = 'packs';

/** Their names, as the API names the real ones. */
export const SYSTEM_NAME = 'System';
export const PACKS_NAME = 'Packs';

/** Whether a folder is a placeholder, not one the API has. */
export const isPlaceholder = (f: Pick<Folder, 'id'>): boolean =>
	f.id === PLACEHOLDER_SYSTEM || f.id === PLACEHOLDER_PACKS;

/** A top-level System folder. */
export const isSystemRoot = (f: Pick<Folder, 'system' | 'parentId'>): boolean =>
	f.system && !f.parentId;

/** The top-level Packs folder (the API finds it by name, ignoring case). */
export const isPacks = (f: Pick<Folder, 'system' | 'parentId' | 'name'>): boolean =>
	!f.system && !f.parentId && f.name.toLowerCase() === PACKS_NAME.toLowerCase();

/** Where a top-level folder sorts: System, then Packs, then the rest. */
export const folderRank = (f: Pick<Folder, 'system' | 'parentId' | 'name'>): number =>
	f.system ? 0 : isPacks(f) ? 1 : 2;

/** The placeholders for the special folders `folders` doesn't have yet. */
export function placeholders(folders: readonly Folder[], kind: Folder['kind']): Folder[] {
	const make = (id: string, name: string, system: boolean): Folder => ({
		id,
		name,
		system,
		kind,
		orgId: '',
		parentId: null,
		items: 0,
		createdAt: ''
	});
	const out: Folder[] = [];
	if (!folders.some(isSystemRoot)) out.push(make(PLACEHOLDER_SYSTEM, SYSTEM_NAME, true));
	if (!folders.some(isPacks)) out.push(make(PLACEHOLDER_PACKS, PACKS_NAME, false));
	return out;
}
