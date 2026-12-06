/**
 * Helpers for the library editors (scripts, snippets) laid out like the
 * workflow editor.
 */
import { page } from '$app/state';
import { toast } from '@usehuxley/ui';
import { untrack } from 'svelte';

type Folder = { id: string; name: string; parentId: string | null };

/** The folders an item is filed in, outermost first, for its breadcrumb. */
export function crumbsOf(folders: Folder[], folderId: string | null | undefined): Folder[] {
	const out: Folder[] = [];
	const seen: string[] = [];
	let at = folders.find((f) => f.id === folderId);
	while (at && !seen.includes(at.id)) {
		seen.push(at.id);
		out.unshift(at);
		const parent = at.parentId;
		at = parent ? folders.find((f) => f.id === parent) : undefined;
	}
	return out;
}

/**
 * Shows each action's `message` as a toast (an editor has no room for a
 * status line): red when the action failed. Call it in a component.
 */
export function toastMessages(form: () => unknown) {
	$effect(() => {
		const result = form();
		const message =
			result && typeof result === 'object' && 'message' in result ? result.message : undefined;
		if (typeof message === 'string' && message) {
			const tone = page.status >= 400 ? 'danger' : 'success';
			// Pushing reads the toasts: untracked, or each push would run this again.
			untrack(() => toast.push({ title: message, tone }));
		}
	});
}
