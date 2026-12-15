import type { SubmitFunction } from '$app/forms';
import { toast } from '@usehuxley/ui';

/** Updates the page after a form action, saying how it went. */
export const done =
	(message: string | null, after?: () => void): SubmitFunction =>
	({ formElement }) =>
	async ({ result, update }) => {
		await update({ reset: false });
		if (result.type === 'success') {
			if (message) toast.push({ title: message, tone: 'success' });
			if (formElement.dataset.reset !== undefined) formElement.reset();
			after?.();
		} else if (result.type === 'failure') {
			const failed = result.data as { message?: string } | undefined;
			toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
		}
	};
