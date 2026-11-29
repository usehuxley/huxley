import type { SubmitFunction } from '$app/forms';
import { toast } from '@usehuxley/ui';

/**
 * `use:enhance` that toasts the action's message, then calls `after` on
 * success. `pending` hears when the request starts and ends.
 */
export function toasted(
	after?: (data: Record<string, unknown>) => void,
	pending?: (on: boolean) => void
): SubmitFunction {
	return () => {
		pending?.(true);
		return async ({ result, update }) => {
			pending?.(false);
			await update();
			const data =
				result.type === 'success' || result.type === 'failure'
					? ((result.data ?? {}) as Record<string, unknown>)
					: {};
			const message = typeof data.message === 'string' ? data.message : undefined;
			if (result.type === 'success') {
				toast.push({ title: message ?? 'Done.', tone: 'success' });
				after?.(data);
			} else if (result.type === 'failure') {
				toast.push({ title: message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
	};
}
