// Unsaved edits in an engine editor, kept for this browser tab so that
// leaving the page (another tab in the tab bar, a link) doesn't lose them.
// They come back when the editor opens again, as long as the saved draft
// hasn't changed since they were made (its revision); saving clears them.

import { untrack } from 'svelte';
import { toast, tray } from '@usehuxley/ui';

type Kept<T> = { revision: number; value: T };

const PREFIX = 'hx-unsaved:';
const storageKey = (key: string) => `${PREFIX}${key}`;

/** The edits kept for `key`, if any. */
export function readUnsaved<T>(key: string): Kept<T> | undefined {
	try {
		const raw = sessionStorage.getItem(storageKey(key));
		const kept = raw ? (JSON.parse(raw) as Kept<T>) : undefined;
		return typeof kept?.revision === 'number' ? kept : undefined;
	} catch {
		return undefined;
	}
}

/** Keeps `value` as the edits for `key`, or forgets them (`undefined`). */
export function writeUnsaved<T>(key: string, revision: number, value: T | undefined) {
	try {
		if (value === undefined) sessionStorage.removeItem(storageKey(key));
		else sessionStorage.setItem(storageKey(key), JSON.stringify({ revision, value }));
	} catch {
		// Storage is full or unavailable: not kept.
	}
}

/** Whether edits are kept for `key`. */
export const hasUnsaved = (key: string) => readUnsaved(key) !== undefined;

/**
 * Keeps an editor's unsaved edits while it's open, and puts them back when
 * it opens again. Call it after the page's own "start from the saved draft"
 * effects, so the edits land on top of them.
 */
export function keepUnsaved<T>(editor: {
	/** The item, e.g. `workflow:<id>`. */
	key: () => string;
	/** The saved draft's revision the edits were made on. */
	revision: () => number;
	/** Whether there are edits the draft doesn't have. */
	unsaved: () => boolean;
	/** The edits, to keep (plain data). */
	value: () => T;
	/** Puts kept edits back into the editor. */
	restore: (value: T) => void;
}): { discard: () => void } {
	// A string, so a refresh of the page's data (after a save, say) that
	// leaves the item the same doesn't count as opening it again.
	const current = $derived(editor.key());
	let ready = $state<string | null>(null);

	// On opening (and on moving to another item): put back what was kept.
	$effect(() => {
		const key = current;
		untrack(() => {
			const kept = readUnsaved<T>(key);
			if (kept && kept.revision === editor.revision()) {
				editor.restore(kept.value);
				toast.push({ title: 'Your unsaved changes are back.' });
			} else if (kept) {
				writeUnsaved(key, 0, undefined);
				toast.push({
					title: 'Unsaved changes were dropped: the draft was saved elsewhere since.',
					tone: 'danger'
				});
			}
		});
		ready = key;
	});

	// While it's open: keep the edits, or forget them once saved.
	$effect(() => {
		const key = current;
		if (ready !== key) return;
		const unsaved = editor.unsaved();
		const revision = editor.revision();
		writeUnsaved(key, revision, unsaved ? $state.snapshot(editor.value()) : undefined);
		// Its tab shows it (the editor opens its tab, under the same key).
		tray.update(key, { unsaved });
	});

	return {
		discard: () => untrack(() => writeUnsaved(current, 0, undefined))
	};
}
