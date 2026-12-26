<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Button, Card, Field, Input, Switch, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let s = $derived(data.settings);

	const said: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			toast.push({
				title: (back as { message?: string } | undefined)?.message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
		};
</script>

<PageTitle title="Secret Links · Settings" />

<Card
	title="Secret Links"
	description="Defaults and limits for one-time links. Links already made keep theirs. Turn the feature on or off under Modules; who may make them is the secret_link:create permission (in roles)."
>
	<form method="POST" action="?/save" class="grid gap-4 md:grid-cols-2" use:enhance={said}>
		<Field label="Views by default" for="defaultViews">
			<Input
				id="defaultViews"
				name="defaultViews"
				type="number"
				min="1"
				max="100"
				value={s.defaultViews}
			/>
		</Field>
		<Field label="Most views" for="maxViews">
			<Input id="maxViews" name="maxViews" type="number" min="1" max="100" value={s.maxViews} />
		</Field>
		<Field label="Lasts by default (hours)" for="defaultHours">
			<Input
				id="defaultHours"
				name="defaultHours"
				type="number"
				min="1"
				max="2160"
				value={s.defaultHours}
			/>
		</Field>
		<Field label="Lasts at most (days)" for="maxDays">
			<Input id="maxDays" name="maxDays" type="number" min="1" max="90" value={s.maxDays} />
		</Field>
		<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
			<Switch name="retrievalStep" checked={s.retrievalStep} />
			Ask for a click before revealing, by default
		</label>
		<label class="flex items-center gap-3 text-sm text-fg">
			<Switch name="allowFiles" checked={s.allowFiles} />
			Links may carry a file
		</label>
		<Field label="Largest file (KiB)" for="maxFileKb">
			<Input
				id="maxFileKb"
				name="maxFileKb"
				type="number"
				min="1"
				max="10240"
				value={s.maxFileKb}
			/>
		</Field>
		<Field
			label="Keep answered requests (days)"
			for="keepReceivedDays"
			hint="What a client sends with a secret request is deleted after this, unless it's saved to the vault or the request is closed first. 1 to 90."
			class="md:col-span-2"
		>
			<Input
				id="keepReceivedDays"
				name="keepReceivedDays"
				type="number"
				min="1"
				max="90"
				value={s.keepReceivedDays}
				class="max-w-40"
			/>
		</Field>
		<div class="md:col-span-2">
			<Button type="submit" variant="primary">Save</Button>
		</div>
	</form>
</Card>
