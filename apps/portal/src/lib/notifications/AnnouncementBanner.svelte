<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { CircleAlert, Info, TriangleAlert, X } from '@lucide/svelte';
	import type { components } from '@usehuxley/api-client';

	/** An unread announcement from the MSP, shown at the top of the portal. */
	let { notice }: { notice: components['schemas']['PortalNotification'] } = $props();

	const tones = {
		info: 'border-info bg-info-soft',
		warning: 'border-warning bg-warning-soft',
		critical: 'border-danger bg-danger-soft'
	} as const;
	let Icon = $derived(
		notice.severity === 'critical'
			? CircleAlert
			: notice.severity === 'warning'
				? TriangleAlert
				: Info
	);
</script>

<section
	class="flex items-start gap-3 rounded-card border p-3 text-sm text-fg {tones[notice.severity]}"
	role={notice.severity === 'critical' ? 'alert' : 'status'}
	aria-label="Announcement: {notice.title}"
>
	<Icon size={18} class="mt-0.5 shrink-0" aria-hidden="true" />
	<div class="min-w-0 flex-1">
		<p class="font-medium">{notice.title}</p>
		<a
			href={resolve('/(portal)/notifications/[id]', { id: notice.id })}
			class="text-fg-muted hover:underline"
		>
			Read More
		</a>
	</div>
	<form method="POST" action="/notifications?/read" use:enhance>
		<input type="hidden" name="id" value={notice.id} />
		<button
			type="submit"
			class="rounded-control p-1 text-fg-muted hover:bg-surface hover:text-fg"
			aria-label="Dismiss “{notice.title}”"
		>
			<X size={16} />
		</button>
	</form>
</section>
